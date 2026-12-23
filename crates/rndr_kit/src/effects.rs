//! What [`handle`](crate::UiConsumer::handle) asks for besides changing
//! state: work off the UI thread, actions that arrive later, focus and the
//! clipboard.
//!
//! The asks are made on a [`Cx`] and carried out once `handle` returns.
//! What they produce comes back to `handle` as an action, on the UI thread,
//! in the frame it is ready. The screen owns what it asked for: mounting
//! another screen of its type cancels all of it.

use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use rndr_core::{events, Clipboard, Event, TaskHandle, TimerHandle, World};

use crate::UiConsumer;

/// A spawned task, its output boxed where it is known to be `Send`.
type Task = Pin<Box<dyn Future<Output = Box<dyn Any + Send>> + Send>>;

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

enum Work<A> {
    Task(Task),
    After(Duration, A),
    Cancel,
    Focus(String),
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
    /// Where focus goes once the view is synced.
    focus: Option<String>,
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
                    self.focus = Some(path);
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
            Guard::Task(task) => !task.is_cancelled(),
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
        out.into_iter().map(|(_, action)| action).collect()
    }

    /// Where focus was asked to go, once.
    pub(crate) fn take_focus(&mut self) -> Option<String> {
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
