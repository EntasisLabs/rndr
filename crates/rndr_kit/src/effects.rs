//! What [`handle`](crate::UiConsumer::handle) asks for besides changing
//! state: work off the UI thread, streams of actions from it, actions that
//! arrive later, focus and the clipboard.
//!
//! The asks are made on a [`Cx`] and carried out once `handle` returns.
//! What they produce comes back to `handle` as an action, on the UI thread,
//! in the frame it is ready. The screen owns what it asked for: mounting
//! another screen of its type cancels all of it.

use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rndr_core::{
    events, feed, Clipboard, Event, Feed, FeedConfig, FeedError, TaskHandle, TimerHandle, World,
};

use crate::UiConsumer;

/// A spawned task, its output boxed where it is known to be `Send`.
type Task = Pin<Box<dyn Future<Output = Box<dyn Any + Send>> + Send>>;
/// A stream's work, given its sender and id once they exist.
type Producer =
    Box<dyn FnOnce(feed::Sender<Streamed>, u64) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;
/// One streamed action, kept outside the event so a full queue can be
/// retried. `None` marks the end of the stream.
type Slot = Arc<Mutex<Option<Box<dyn Any + Send>>>>;

/// What `handle` asks for. It is given to every
/// [`handle`](crate::UiConsumer::handle) call and carried out when that call
/// returns.
///
/// ```
/// use std::time::Duration;
/// use rndr_kit::{view, Cx, UiConsumer, View};
///
/// #[derive(Default)]
/// struct Search {
///     query: String,
///     hits: Vec<String>,
/// }
///
/// #[derive(Clone)]
/// enum Act {
///     Typed(String),
///     Run,
///     Found(Vec<String>),
/// }
///
/// impl UiConsumer for Search {
///     type Action = Act;
///
///     #[view]
///     fn view(&self) -> View<Act> {
///         let found = self.hits.len();
///         Column {
///             query: TextField("Search", value = &self.query, on_change = Typed),
///             hits: Text("{found} found"),
///         }
///     }
///
///     fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
///         match action {
///             Act::Typed(text) => {
///                 self.query = text;
///                 // Typing again before 300 ms have passed starts the wait
///                 // over, and drops a search still running.
///                 cx.after(Duration::from_millis(300), Act::Run).key("search");
///             }
///             Act::Run => {
///                 let query = self.query.clone();
///                 cx.spawn(async move { Act::Found(find(&query)) }).key("search");
///             }
///             Act::Found(hits) => self.hits = hits,
///         }
///     }
/// }
/// # fn find(query: &str) -> Vec<String> { vec![query.to_string()] }
/// ```
pub struct Cx<C: UiConsumer + ?Sized> {
    asks: Vec<Asked<C::Action>>,
}

impl<C: UiConsumer + ?Sized> Cx<C> {
    /// A context that asks for nothing yet, such as to call `handle` in a
    /// test of the screen's state.
    pub fn new() -> Self {
        Self { asks: Vec::new() }
    }

    /// Run `task` off the UI thread. What it returns comes back to `handle`.
    ///
    /// It is polled on rndr's background workers, so a short blocking call,
    /// such as reading a file, is fine; a long one holds up other tasks.
    /// [`rndr_core::sleep`] waits on the app's clock. A task that panics
    /// sends nothing.
    pub fn spawn<F>(&mut self, task: F) -> Ask<'_, C::Action>
    where
        F: Future<Output = C::Action> + Send + 'static,
        C::Action: Send + 'static,
    {
        self.push(Work::Task(Box::pin(async move {
            Box::new(task.await) as Box<dyn Any + Send>
        })))
    }

    /// Run `work` off the UI thread, sending actions to `handle` as it goes,
    /// in order, such as lines of a file or progress. A burst sent between
    /// two frames arrives in one. The stream is pending until `work`
    /// returns; with a key, the next ask with that key stops it.
    ///
    /// ```
    /// # use rndr_kit::{Cx, UiConsumer, View};
    /// # #[derive(Clone)] enum Act { Line(String), Done }
    /// # struct Log; impl UiConsumer for Log { type Action = Act;
    /// # fn view(&self) -> View<Act> { unimplemented!() }
    /// # fn handle(&mut self, _: Act, cx: &mut Cx<Self>) {
    /// cx.stream(|lines| async move {
    ///     for n in 1..=3 {
    ///         if lines.send(Act::Line(format!("line {n}"))).await.is_err() {
    ///             return; // stopped: replaced, cancelled or unmounted
    ///         }
    ///     }
    ///     let _ = lines.send(Act::Done).await;
    /// })
    /// .key("tail");
    /// # } }
    /// ```
    pub fn stream<F, Fut>(&mut self, work: F) -> Ask<'_, C::Action>
    where
        F: FnOnce(Sink<C::Action>) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
        C::Action: Send + 'static,
    {
        let producer: Producer = Box::new(move |tx, id| {
            let sink = Sink {
                tx,
                id,
                _action: PhantomData,
            };
            let end = sink.clone();
            Box::pin(async move {
                work(sink).await;
                let _ = end.push(Arc::new(Mutex::new(None))).await;
            })
        });
        self.push(Work::Stream(producer))
    }

    /// Send `action` to `handle` once `delay` has passed.
    pub fn after(&mut self, delay: Duration, action: C::Action) -> Ask<'_, C::Action> {
        self.push(Work::After(delay, action))
    }

    /// Drop the pending ask with `key`, if there is one: its action never
    /// arrives. A task is told to stop at its next `.await`.
    pub fn cancel(&mut self, key: impl Into<String>) {
        self.asks.push(Asked {
            key: Some(key.into()),
            work: Work::Cancel,
        });
    }

    /// Put keyboard focus on what is at `path` once the new view is on
    /// screen, so it can be something this same `handle` added. The last
    /// one asked for wins. A path with nothing there, or something that
    /// can't take focus, is a [`Problem`](crate::Problem).
    pub fn focus(&mut self, path: impl Into<String>) {
        self.asks.push(Asked {
            key: None,
            work: Work::Focus(path.into()),
        });
    }

    /// Take keyboard focus away once the new view is on screen, so nothing
    /// has it, such as after submitting a search. A field that had it
    /// publishes its text first, as when focus moves. This and
    /// [`focus`](Self::focus) share one slot: the last asked for wins.
    pub fn unfocus(&mut self) {
        self.asks.push(Asked {
            key: None,
            work: Work::Unfocus,
        });
    }

    /// Put `text` on the clipboard.
    pub fn copy(&mut self, text: impl Into<String>) {
        self.asks.push(Asked {
            key: None,
            work: Work::Copy(text.into()),
        });
    }

    /// Send what is on the clipboard to `handle` as `make(text)`, on the
    /// next frame. Empty when there is nothing, or nothing that is text.
    pub fn paste(&mut self, make: impl FnOnce(String) -> C::Action + 'static) {
        self.asks.push(Asked {
            key: None,
            work: Work::Paste(Box::new(make)),
        });
    }

    /// Whether nothing has been asked for.
    pub fn is_empty(&self) -> bool {
        self.asks.is_empty()
    }

    /// How many asks were made, cancels included.
    pub fn len(&self) -> usize {
        self.asks.len()
    }

    fn push(&mut self, work: Work<C::Action>) -> Ask<'_, C::Action> {
        self.asks.push(Asked { key: None, work });
        let ask = self.asks.last_mut().expect("pushed above");
        Ask { ask }
    }

    pub(crate) fn take(&mut self) -> Vec<Asked<C::Action>> {
        std::mem::take(&mut self.asks)
    }
}

impl<C: UiConsumer + ?Sized> Default for Cx<C> {
    fn default() -> Self {
        Self::new()
    }
}

/// One ask on a [`Cx`]. Give it a key to make it replaceable.
pub struct Ask<'a, A> {
    ask: &'a mut Asked<A>,
}

pub(crate) struct Asked<A> {
    key: Option<String>,
    work: Work<A>,
}

impl<A> Ask<'_, A> {
    /// Replace the pending ask with the same key, whose action then never
    /// arrives. Spawned tasks and delays share keys, so a delay and the
    /// search it starts can both be dropped by the next keystroke.
    pub fn key(self, key: impl Into<String>) {
        self.ask.key = Some(key.into());
    }
}

/// Where a [`Cx::stream`] sends its actions.
pub struct Sink<A> {
    tx: feed::Sender<Streamed>,
    id: u64,
    _action: PhantomData<fn(A)>,
}

impl<A> Clone for Sink<A> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            id: self.id,
            _action: PhantomData,
        }
    }
}

/// The stream was stopped: replaced by an ask with its key, cancelled, or
/// its screen was mounted again. Nothing more it sends arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the stream was stopped")
    }
}

impl std::error::Error for Stopped {}

impl<A: Send + 'static> Sink<A> {
    /// Send `action` to `handle`. Waits while many are already waiting for
    /// the UI, so a fast producer can't run ahead of it.
    pub async fn send(&self, action: A) -> Result<(), Stopped> {
        self.push(Arc::new(Mutex::new(Some(Box::new(action)))))
            .await
    }

    /// Whether the stream was stopped, for work that does not send often.
    pub fn is_stopped(&self) -> bool {
        self.tx.is_cancelled()
    }
}

impl<A> Sink<A> {
    async fn push(&self, slot: Slot) -> Result<(), Stopped> {
        loop {
            let event = Streamed {
                id: self.id,
                value: Arc::clone(&slot),
            };
            match self.tx.try_send(event) {
                Ok(()) => return Ok(()),
                // Wait for the UI to take some; the app clock moves a frame
                // at a time, so this is the next frame, not a spin.
                Err(FeedError::Full) => rndr_core::sleep(Duration::from_millis(1)).await,
                Err(_) => return Err(Stopped),
            }
        }
    }
}

/// What a stream sent.
struct Streamed {
    id: u64,
    value: Slot,
}
impl Event for Streamed {}

enum Work<A> {
    Task(Task),
    Stream(Producer),
    After(Duration, A),
    Cancel,
    Focus(String),
    Unfocus,
    Copy(String),
    Paste(Box<dyn FnOnce(String) -> A>),
}

/// What a spawned task or a delay produced. One event type for every
/// screen; each screen takes only its own ids.
struct Done {
    id: u64,
    value: Mutex<Option<Box<dyn Any + Send>>>,
}
impl Event for Done {}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Dropping a guard cancels what it guards.
enum Guard {
    Task(TaskHandle),
    // The feed closes the sender when dropped; the handle stops the task.
    Stream(#[allow(dead_code)] Feed<Streamed>, TaskHandle),
    // Only ever dropped.
    Timer(#[allow(dead_code)] TimerHandle),
}

struct Live<A> {
    key: Option<String>,
    /// A delay's action, which stays on the UI thread.
    action: Option<A>,
    guard: Guard,
}

/// What one screen asked for that has not come back.
pub(crate) struct Running<A> {
    live: HashMap<u64, Live<A>>,
    keys: HashMap<String, u64>,
    /// Where focus goes once the view is synced: a path, or `None` for
    /// nowhere.
    focus: Option<Option<String>>,
}

impl<A> Default for Running<A> {
    fn default() -> Self {
        Self {
            live: HashMap::new(),
            keys: HashMap::new(),
            focus: None,
        }
    }
}

impl<A: 'static> Running<A> {
    /// Start what `handle` asked for, in the order it asked.
    pub(crate) fn start(&mut self, world: &mut World, asks: Vec<Asked<A>>) {
        for Asked { key, work } in asks {
            if let Some(key) = &key {
                if let Some(old) = self.keys.remove(key) {
                    // Dropping the guard cancels it.
                    self.live.remove(&old);
                }
            }
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let (guard, action) = match work {
                Work::Cancel => continue,
                Work::Focus(path) => {
                    self.focus = Some(Some(path));
                    continue;
                }
                Work::Unfocus => {
                    self.focus = Some(None);
                    continue;
                }
                Work::Copy(text) => {
                    copy(world, text);
                    continue;
                }
                Work::Paste(make) => {
                    let text = world
                        .resource::<Clipboard>()
                        .map(|c| c.text.clone())
                        .unwrap_or_default();
                    // A zero delay is due on the next pump, and wakes it.
                    let done = Done {
                        id,
                        value: Mutex::new(None),
                    };
                    let handle = rndr_core::after(world, Duration::ZERO, done);
                    (Guard::Timer(handle), Some(make(text)))
                }
                Work::Stream(producer) => {
                    let (feed, tx) = feed::open::<Streamed>(world, FeedConfig::queue(64));
                    let task = rndr_core::spawn_detached(world, producer(tx, id));
                    (Guard::Stream(feed, task), None)
                }
                Work::Task(task) => {
                    let handle = rndr_core::spawn(world, async move {
                        let value = task.await;
                        Done {
                            id,
                            value: Mutex::new(Some(value)),
                        }
                    });
                    (Guard::Task(handle), None)
                }
                Work::After(delay, action) => {
                    let done = Done {
                        id,
                        value: Mutex::new(None),
                    };
                    let handle = rndr_core::after(world, delay, done);
                    (Guard::Timer(handle), Some(action))
                }
            };
            if let Some(key) = &key {
                self.keys.insert(key.clone(), id);
            }
            self.live.insert(id, Live { key, action, guard });
        }
    }

    /// The actions that came back this frame, oldest ask first.
    pub(crate) fn arrived(&mut self, world: &World) -> Vec<A> {
        // A task that panicked is cancelled and will send nothing.
        self.live.retain(|_, live| match &live.guard {
            Guard::Task(task) | Guard::Stream(_, task) => !task.is_cancelled(),
            Guard::Timer(_) => true,
        });
        self.keys.retain(|_, id| self.live.contains_key(id));
        let mut out: Vec<(u64, A)> = Vec::new();
        for done in events::<Done>(world) {
            let Some(live) = self.live.remove(&done.id) else {
                continue;
            };
            if let Some(key) = &live.key {
                self.keys.remove(key);
            }
            let value = done
                .value
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            let action = match (live.action, value) {
                (Some(action), _) => action,
                (None, Some(value)) => match value.downcast::<A>() {
                    Ok(action) => *action,
                    Err(_) => continue,
                },
                (None, None) => continue,
            };
            out.push((done.id, action));
        }
        out.sort_by_key(|(id, _)| *id);
        let mut out: Vec<A> = out.into_iter().map(|(_, action)| action).collect();
        // Streams after, each in the order it sent.
        for streamed in events::<Streamed>(world) {
            let Some(live) = self.live.get(&streamed.id) else {
                continue;
            };
            let value = streamed
                .value
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            match value {
                Some(value) => {
                    if let Ok(action) = value.downcast::<A>() {
                        out.push(*action);
                    }
                }
                None => {
                    if let Some(key) = &live.key {
                        self.keys.remove(key);
                    }
                    self.live.remove(&streamed.id);
                }
            }
        }
        out
    }

    /// Where focus was asked to go, once: `Some(None)` is nowhere.
    pub(crate) fn take_focus(&mut self) -> Option<Option<String>> {
        self.focus.take()
    }

    /// How many asks have not come back.
    pub(crate) fn pending(&self) -> usize {
        self.live.len()
    }
}

/// Write `text` as the clipboard's plain text, for the runner to push out.
fn copy(world: &mut World, text: String) {
    if world.resource::<Clipboard>().is_none() {
        world.insert_resource(Clipboard::default());
    }
    let clipboard = world.resource_mut::<Clipboard>().expect("inserted above");
    clipboard.html.clear();
    clipboard.html_text = text.clone();
    clipboard.text = text;
    clipboard.dirty = true;
}
