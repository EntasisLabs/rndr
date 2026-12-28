//! Drive a screen without a window: through core's own input, on a clock
//! that moves 16 ms a frame, so every run is the same.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rndr_core::{
    request_focus, try_activate, try_apply_access, AccessCommand, AccessCommandResult,
    ActivationResult, App, Entity, FileDialog, Focus, Input, KeyEvent, ManualClock, Modifiers,
    NamedKey, Rect, Viewport, World,
};
use rndr_ui::desktop::{RadioHandle, SegmentedHandle};
use rndr_ui::menu::MenuHandle;
use rndr_ui::selection::{OptionId, SelectionHandle};
use rndr_ui::{apply_theme_bridge, UiPlugin, UiTheme};

use crate::element::{Element, Look};
use crate::outline::render;
use crate::reorder::Place;
use crate::surface::{self, paths};
use crate::tree::{UiConsumer, View};

/// One frame of the fake clock.
const FRAME: Duration = Duration::from_millis(16);

/// The edge of a pane that [`Harness::split`] drops a document on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The new pane goes to the left.
    Left,
    /// The new pane goes to the right.
    Right,
    /// The new pane goes on top.
    Above,
    /// The new pane goes below.
    Below,
}

/// A screen in a headless app, driven by path.
///
/// ```
/// use rndr_kit::{view, Cx, Harness, UiConsumer, View};
///
/// #[derive(Default)]
/// struct Count(i32);
/// #[derive(Clone)]
/// struct Add;
///
/// impl UiConsumer for Count {
///     type Action = Add;
///     #[view]
///     fn view(&self) -> View<Add> {
///         Row { n: Text("{self.0}"), add: Button("Add", on_press = Add) }
///     }
///     fn handle(&mut self, Add: Add, _: &mut Cx<Self>) {
///         self.0 += 1;
///     }
/// }
///
/// let mut ui = Harness::new(Count::default());
/// ui.run("press add\npress add\nexpect n \"2\"").unwrap();
/// assert_eq!(ui.screen().0, 2);
/// ```
pub struct Harness<C> {
    app: App,
    clock: Arc<ManualClock>,
    size: (f32, f32),
    _screen: std::marker::PhantomData<C>,
}

impl<C> Harness<C>
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    /// The screen in an 800 by 600 headless app with the default theme.
    pub fn new(screen: C) -> Self {
        Self::build(screen, (800.0, 600.0), |_| {})
    }

    /// The screen at `size`, after `setup` has had the world, such as to
    /// add a text engine or change the theme.
    pub fn build(screen: C, size: (f32, f32), setup: impl FnOnce(&mut World)) -> Self {
        let mut app = App::new();
        let clock = Arc::new(ManualClock::new());
        app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
        app.add_plugin(UiPlugin);
        let world = app.world_mut();
        world.insert_resource(Viewport::new(size.0, size.1));
        apply_theme_bridge(world, UiTheme::default());
        setup(world);
        let root = surface::window_root(world);
        surface::mount(&mut app, root, screen);
        let mut harness = Self {
            app,
            clock,
            size,
            _screen: std::marker::PhantomData,
        };
        harness.frame();
        harness
    }

    /// The app, such as to draw a frame of it.
    pub fn app(&mut self) -> &mut App {
        &mut self.app
    }

    /// Show the screen light, dark, or as the desktop prefers, as
    /// `Shell::appearance` does. A harness starts light, on a desktop with
    /// no preference; `rndr_core::publish_system_appearance` changes that.
    pub fn appearance(&mut self, appearance: crate::Appearance) -> &mut Self {
        crate::appearance::install(&mut self.app, appearance);
        self.frame();
        self
    }

    /// The size it is laid out at.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// The screen's state.
    pub fn screen(&self) -> &C {
        surface::screen::<C>(self.app.world()).expect("the harness keeps its screen mounted")
    }

    /// Run one frame, 16 ms after the last.
    pub fn frame(&mut self) {
        self.clock.advance(FRAME);
        self.app.update();
        // What happened in a frame is over after it, as in a window: a key
        // nothing takes is dropped rather than seen again by the next one.
        if let Some(input) = self.app.world_mut().resource_mut::<Input>() {
            input.pointer.pressed = false;
            input.pointer.released = false;
            input.pointer.press_at = None;
            input.scroll = [0.0; 2];
            input.keys.clear();
        }
    }

    /// Let `ms` milliseconds pass, a frame at a time.
    pub fn wait(&mut self, ms: u64) {
        let frames = ms.div_ceil(FRAME.as_millis() as u64).max(1);
        for _ in 0..frames {
            self.frame();
        }
    }

    /// The path of what has keyboard focus, when it is on this screen.
    pub fn focused(&self) -> Option<String> {
        let world = self.app.world();
        let entity = world.resource::<Focus>()?.entity?;
        paths::<C>(world)
            .into_iter()
            .find(|path| surface::entity::<C>(world, path) == Some(entity))
    }

    /// The clipboard's text.
    pub fn clipboard(&self) -> String {
        self.app
            .world()
            .resource::<rndr_core::Clipboard>()
            .map(|c| c.text.clone())
            .unwrap_or_default()
    }

    /// Put `text` on the clipboard, as copying in another app would.
    pub fn set_clipboard(&mut self, text: &str) {
        let world = self.app.world_mut();
        if world.resource::<rndr_core::Clipboard>().is_none() {
            world.insert_resource(rndr_core::Clipboard::default());
        }
        let clipboard = world
            .resource_mut::<rndr_core::Clipboard>()
            .expect("inserted above");
        clipboard.text = text.to_string();
    }

    /// How many of the screen's asks on [`Cx`](crate::Cx) have not come
    /// back.
    pub fn pending(&self) -> usize {
        surface::pending::<C>(self.app.world())
    }

    /// Run frames until every ask on [`Cx`](crate::Cx) has come back,
    /// including those the results ask for in turn. Time passes as it
    /// does, so a delay is waited out. While a spawned task or stream is
    /// out, each frame also waits a millisecond of real time, for work that
    /// waits on the world, such as tokio's timers or a socket. An error
    /// after 60 s of app time.
    pub fn settle(&mut self) -> Result<(), String> {
        let limit = 60_000 / FRAME.as_millis() as u64;
        for _ in 0..limit {
            if self.pending() == 0 {
                return Ok(());
            }
            if surface::asked_file::<C>(self.app.world()) {
                // Nothing but an answer comes back from a dialog.
                return Err(
                    "a file dialog is waiting: answer it with `file PATH` or `file cancel`".into(),
                );
            }
            if surface::working::<C>(self.app.world()) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            self.frame();
        }
        Err(format!(
            "{} asks were still pending after 60 s",
            self.pending()
        ))
    }

    /// Answer the file dialog the screen asked for with
    /// [`Cx::pick_file`](crate::Cx::pick_file): with `path`, as if the user
    /// chose it, or with `None`, as if they cancelled. Returns the dialog
    /// that was asked for, to check its kind, title and filters.
    pub fn choose_file(&mut self, path: Option<&Path>) -> Result<FileDialog, String> {
        let world = self.app.world_mut();
        let dialog = rndr_core::take_file_dialog(world)
            .ok_or("no file dialog was asked for, or it was answered already")?;
        let path = path.map(Path::to_path_buf);
        rndr_core::send(world, rndr_core::FileChosen { path });
        self.frame();
        Ok(dialog)
    }

    /// Click the button, checkbox or switch at `path`.
    pub fn press(&mut self, path: &str) -> Result<(), String> {
        // An item of the native menu bar is picked as the platform would.
        if let Some(item) = crate::surface::app_item::<C>(self.app.world(), path) {
            if !item.pickable {
                return Err(format!("`{path}` can't be picked: it is disabled"));
            }
            rndr_core::push_app_menu_pick(self.app.world_mut(), item.id);
            self.frame();
            return Ok(());
        }
        let view = self.screen().view();
        match view.find(path).map(|v| &v.element) {
            Some(Element::Palette(_)) => return self.open_palette(path),
            Some(Element::MenuItem(_)) if in_palette(&view, path) => {
                return self.pick_command(&view, path);
            }
            Some(Element::MenuItem(_)) => return self.pick(path),
            Some(Element::TreeItem(_) | Element::TreeBranch(_)) => {
                return self.click_node(path);
            }
            _ => {}
        }
        let target = self.find(path)?;
        // A click focuses what it lands on, when that can take focus.
        request_focus(self.app.world_mut(), target);
        match try_activate(self.app.world_mut(), target) {
            ActivationResult::Accepted => {
                // The button of the pointer comes up, as at the end of any click.
                if let Some(input) = self.app.world_mut().resource_mut::<Input>() {
                    input.pointer.released = true;
                }
                self.frame();
                // A workspace says what its tabs did a frame later.
                if surface::doc_view::<C>(self.app.world(), target).is_some() {
                    self.frame();
                }
                Ok(())
            }
            _ => Err(format!(
                "`{path}` can't be pressed: it is disabled or not a button"
            )),
        }
    }

    /// Click the row of the tree node at `path`, which has to be showing.
    fn click_node(&mut self, path: &str) -> Result<(), String> {
        let row = self.row_of(path)?;
        match try_activate(self.app.world_mut(), row) {
            ActivationResult::Accepted => {
                self.frame();
                Ok(())
            }
            _ => Err(format!("`{path}` can't be selected: it is disabled")),
        }
    }

    /// Open the palette at `path`, as its keys would.
    fn open_palette(&mut self, path: &str) -> Result<(), String> {
        let handle = crate::surface::palette::<C>(self.app.world())
            .ok_or_else(|| format!("`{path}` is not on screen"))?;
        if !crate::mount::open_palette(self.app.world_mut(), handle) {
            return Err(format!("`{path}` did not open: a modal covers it"));
        }
        self.frame();
        Ok(())
    }

    /// Open the palette, move to the command at `path` and press Enter.
    fn pick_command(&mut self, view: &View<C::Action>, path: &str) -> Result<(), String> {
        if view.press(path).is_none() {
            return Err(format!(
                "`{path}` can't be picked: it is disabled, or it sends nothing"
            ));
        }
        let handle = crate::surface::palette::<C>(self.app.world())
            .ok_or_else(|| format!("`{path}` is not on screen"))?;
        if !handle.is_open(self.app.world()) {
            self.open_palette(path)?;
        }
        let id = rndr_ui::collections::ItemId(crate::mount::item_id(path) & !(1 << 63));
        let list = rndr_ui::collections::VirtualViewHandle { root: handle.list };
        // Down from the top, as a person would, then Enter.
        for _ in 0..=list.len(self.app.world()) {
            if list.active(self.app.world()) == Some(id) {
                return self.key("enter");
            }
            self.key("down")?;
        }
        Err(format!("`{path}` is not among the palette's matches"))
    }

    /// Open the menus on the way to the item at `path` and pick it.
    fn pick(&mut self, path: &str) -> Result<(), String> {
        let view = self.screen().view();
        let parts: Vec<&str> = path.split('/').collect();
        let is_menu = |at: &str| {
            matches!(
                view.find(at).map(|v| &v.element),
                Some(Element::Menu(_) | Element::ContextMenu(_))
            )
        };
        let top = (1..parts.len())
            .find(|&i| is_menu(&parts[..i].join("/")))
            .ok_or_else(|| format!("`{path}` is not in a menu"))?;
        if view.press(path).is_none() {
            return Err(format!(
                "`{path}` can't be picked: it or a menu it is in is disabled, or it sends nothing"
            ));
        }
        let button_path = parts[..top].join("/");
        let context = matches!(
            view.find(&button_path).map(|v| &v.element),
            Some(Element::ContextMenu(_))
        );
        let mut button = self.find(&button_path)?;
        if context {
            // A context menu opens on the container it is in.
            button = self
                .app
                .world()
                .get::<rndr_core::Parent>(button)
                .map(|p| p.entity)
                .ok_or_else(|| format!("`{button_path}` is not on screen"))?;
        }
        let open = |world: &World| {
            world
                .entities_with::<rndr_core::AnchoredPopup>()
                .into_iter()
                .map(|root| MenuHandle { root })
                .find(|menu| {
                    world
                        .get::<rndr_core::AnchoredPopup>(menu.root)
                        .map(|p| p.anchor)
                        == Some(button)
                        && menu.is_open(world)
                })
        };
        // A menu that is already open is picked from as it is.
        let menu = match open(self.app.world()) {
            Some(menu) => menu,
            None => {
                if context {
                    self.right_click(button);
                } else {
                    self.press(&button_path)?;
                }
                open(self.app.world())
                    .ok_or_else(|| format!("`{button_path}` did not open its menu"))?
            }
        };
        for i in top + 1..parts.len() {
            let at = parts[..i].join("/");
            if let Some(Element::Menu(sub)) = view.find(&at).map(|v| &v.element) {
                let row = menu
                    .submenu_row(self.app.world(), &sub.label)
                    .ok_or_else(|| format!("`{at}` is disabled"))?;
                self.activate(row, &at)?;
            }
        }
        let id = crate::mount::item_id(&parts[top..].join("/"));
        let row = menu
            .item(self.app.world(), id)
            .ok_or_else(|| format!("nothing at `{path}`"))?;
        self.activate(row, path)
    }

    /// A right button press and release in the middle of `target`.
    fn right_click(&mut self, target: Entity) {
        let rect = self
            .app
            .world()
            .get::<rndr_core::Rect>(target)
            .copied()
            .unwrap_or_default();
        // Where it is drawn: a row gliding into place is hit where it is on
        // its way, not where it will end up.
        let mut at = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
        if let Some(t) = self.app.world().get::<rndr_core::Transform>(target) {
            let m = t.matrix(rect);
            at = [
                m[0] * at[0] + m[2] * at[1] + m[4],
                m[1] * at[0] + m[3] * at[1] + m[5],
            ];
        }
        let set = |ui: &mut Self, pressed: bool, down: bool, released: bool| {
            if let Some(input) = ui.app.world_mut().resource_mut::<Input>() {
                let pointer = &mut input.pointer;
                pointer.position = at;
                pointer.button = rndr_core::PointerButton::Right;
                pointer.press_at = down.then_some(at);
                (pointer.pressed, pointer.down, pointer.released) = (pressed, down, released);
            }
            ui.frame();
        };
        set(self, true, true, false);
        set(self, false, false, true);
        set(self, false, false, false);
    }

    /// Drag the row or tree node at `from` with the pointer and drop it
    /// `place` the one at `onto`, in the same list or tree. Both have to be
    /// on screen. Fails when the list or tree has no `on_move`, or refuses
    /// the drop, as it does into a node's own subtree or a `TreeItem`.
    pub fn drag(&mut self, from: &str, place: Place, onto: &str) -> Result<(), String> {
        use rndr_ui::drag::{DragSource, DropTarget};
        let source = self.row_of(from)?;
        let target = self.row_of(onto)?;
        let world = self.app.world();
        if rndr_core::ancestor_with::<DragSource>(world, source).is_none() {
            return Err(format!(
                "`{from}` can't be dragged: its list or tree has no `on_move`"
            ));
        }
        let target = rndr_core::ancestor_with::<DropTarget>(world, target)
            .ok_or_else(|| format!("nothing can be dropped on `{onto}`"))?;
        let middle = |rect: Rect, along: f32| [rect.x + rect.w / 2.0, rect.y + rect.h * along];
        let rect = |e| world.get::<Rect>(e).copied().unwrap_or_default();
        let start = middle(rect(source), 0.5);
        let along = match place {
            Place::Before => 0.1,
            Place::Into => 0.5,
            Place::After => 0.9,
        };
        let end = middle(rect(target), along);
        if self.pointer_drag(start, end) {
            Ok(())
        } else {
            Err(format!("`{onto}` refused `{from}` there"))
        }
    }

    /// Drag the left button through `points` on the canvas or slider at
    /// `path`, in points from its top left. One point is a click.
    pub fn drag_on(&mut self, path: &str, points: &[[f32; 2]]) -> Result<(), String> {
        let target = self.find(path)?;
        if !self.app.world().has::<rndr_core::OwnsDrag>(target) {
            return Err(format!("`{path}` is not a canvas or slider"));
        }
        let rect = self.app.world().get::<Rect>(target).copied();
        let (Some(rect), Some(last)) = (rect, points.last()) else {
            return Err("write `drag PATH X,Y X,Y`".into());
        };
        let mut step = |at: &[f32; 2], pressed: bool, down: bool, released: bool| {
            if let Some(input) = self.app.world_mut().resource_mut::<Input>() {
                let pointer = &mut input.pointer;
                pointer.position = [rect.x + at[0], rect.y + at[1]];
                pointer.button = rndr_core::PointerButton::Left;
                pointer.press_at = pressed.then_some(pointer.position);
                (pointer.pressed, pointer.down, pointer.released) = (pressed, down, released);
            }
            self.frame();
        };
        for (index, at) in points.iter().enumerate() {
            step(at, index == 0, true, false);
        }
        step(last, false, false, true);
        Ok(())
    }

    /// Drag the workspace document at `from` by its tab onto the `side`
    /// edge of the pane showing `onto`, which splits that pane and puts
    /// `from` in the new half. `onto` can be `from` itself, when its pane
    /// has another document to keep.
    pub fn split(&mut self, from: &str, side: Side, onto: &str) -> Result<(), String> {
        let source = self.find(from)?;
        let target = self.find(onto)?;
        let world = self.app.world();
        let not_doc = |path: &str| format!("`{path}` is not a document in a workspace");
        surface::doc_view::<C>(world, source).ok_or_else(|| not_doc(from))?;
        let body = surface::doc_view::<C>(world, target).ok_or_else(|| not_doc(onto))?;
        // A document not shown is in a hidden panel: aim at what holds that.
        let (mut at, mut area) = (body, body);
        while let Some(parent) = world.get::<rndr_core::Parent>(at).map(|p| p.entity) {
            if world.has::<rndr_core::Hidden>(at) {
                area = parent;
            }
            at = parent;
        }
        let rect = |e| world.get::<Rect>(e).copied().unwrap_or_default();
        let (tab, pane) = (rect(source), rect(area));
        let start = [tab.x + tab.w / 2.0, tab.y + tab.h / 2.0];
        // Just inside the edge, halfway along it.
        const IN: f32 = 8.0;
        let (mid_x, mid_y) = (pane.x + pane.w / 2.0, pane.y + pane.h / 2.0);
        let end = match side {
            Side::Left => [pane.x + IN, mid_y],
            Side::Right => [pane.x + pane.w - IN, mid_y],
            Side::Above => [mid_x, pane.y + IN],
            Side::Below => [mid_x, pane.y + pane.h - IN],
        };
        if self.pointer_drag(start, end) {
            Ok(())
        } else {
            Err(format!("`{onto}`'s pane refused `{from}` there"))
        }
    }

    /// Press at `start`, drag past the slop and over `end`, and let go
    /// there. Whether something took the drop.
    fn pointer_drag(&mut self, start: [f32; 2], end: [f32; 2]) -> bool {
        use rndr_ui::drag::{DragNotice, DragNoticeKind};
        let step = |ui: &mut Self, at: [f32; 2], pressed: bool, down: bool, released: bool| {
            if let Some(input) = ui.app.world_mut().resource_mut::<Input>() {
                let pointer = &mut input.pointer;
                pointer.position = at;
                pointer.button = rndr_core::PointerButton::Left;
                pointer.press_at = down.then_some(start);
                (pointer.pressed, pointer.down, pointer.released) = (pressed, down, released);
            }
            ui.frame();
        };
        step(self, start, true, true, false);
        // Past the slop first, so the press becomes a drag, then over the
        // target for two frames, so a pane's drop cue settles.
        let past = [start[0], start[1] + 1.0 + rndr_ui::drag::DRAG_THRESHOLD];
        step(self, past, false, true, false);
        step(self, end, false, true, false);
        step(self, end, false, true, false);
        step(self, end, false, false, true);
        let dropped = rndr_core::events::<DragNotice>(self.app.world())
            .iter()
            .any(|notice| matches!(notice.kind, DragNoticeKind::Dropped(_)));
        step(self, end, false, false, false);
        dropped
    }

    /// Drag `files` from the desktop over the middle of `path`, as the
    /// platform reports it, without dropping them.
    pub fn hover_files(&mut self, path: &str, files: &[&str]) -> Result<(), String> {
        let at = self.middle_of(path)?;
        for file in files {
            let hover = rndr_core::FileHover::from_report(*file, Some(at));
            rndr_core::send(self.app.world_mut(), hover);
        }
        self.frame();
        Ok(())
    }

    /// Drag `files` from the desktop onto the middle of `path` and let go.
    pub fn drop_files(&mut self, path: &str, files: &[&str]) -> Result<(), String> {
        self.hover_files(path, files)?;
        let at = self.middle_of(path)?;
        for file in files {
            let drop = rndr_core::FileDrop::from_report(*file, Some(at));
            rndr_core::send(self.app.world_mut(), drop);
        }
        self.frame();
        Ok(())
    }

    /// Rest the pointer on the middle of `path` without pressing, as the
    /// user does to open a hover card or a tooltip.
    pub fn point(&mut self, path: &str) -> Result<(), String> {
        let at = self.middle_of(path)?;
        self.move_pointer(at);
        Ok(())
    }

    /// Take the pointer off everything on screen.
    pub fn point_away(&mut self) {
        self.move_pointer([-1.0, -1.0]);
    }

    fn move_pointer(&mut self, at: [f32; 2]) {
        if let Some(input) = self.app.world_mut().resource_mut::<Input>() {
            let pointer = &mut input.pointer;
            pointer.position = at;
            pointer.press_at = None;
            (pointer.pressed, pointer.down, pointer.released) = (false, false, false);
        }
        self.frame();
    }

    /// The files being dragged leave the window, or the drag is called off.
    pub fn leave_files(&mut self) {
        rndr_core::send(self.app.world_mut(), rndr_core::FileHoverCancel);
        self.frame();
    }

    fn middle_of(&self, path: &str) -> Result<[f32; 2], String> {
        let entity = self.find(path)?;
        let rect = self
            .app
            .world()
            .get::<Rect>(entity)
            .copied()
            .unwrap_or_default();
        Ok([rect.x + rect.w / 2.0, rect.y + rect.h / 2.0])
    }

    /// The row of a list, or node of a tree, at `path`.
    fn row_of(&mut self, path: &str) -> Result<Entity, String> {
        let view = self.screen().view();
        if let Some((_, node)) = view.tree_above(path) {
            let tree_path = path[..path.len() - node.len()].trim_end_matches('/');
            let root = self.find(tree_path)?;
            let handle = rndr_ui::tree::TreeHandle { root };
            return handle
                .row(self.app.world(), crate::mount::node_id(node))
                .ok_or_else(|| {
                    format!("`{path}` is not showing: a branch it is in is closed, or it is scrolled away")
                });
        }
        self.find(path)
    }

    fn activate(&mut self, target: Entity, path: &str) -> Result<(), String> {
        request_focus(self.app.world_mut(), target);
        match try_activate(self.app.world_mut(), target) {
            ActivationResult::Accepted => {
                self.frame();
                Ok(())
            }
            _ => Err(format!("`{path}` can't be picked: it is disabled")),
        }
    }

    /// Pick the option labelled `label` in the select, combo box, radio
    /// group or segmented control at `path`, opening it first; or the tab
    /// labelled `label` in the tabs there.
    /// In a [`MultiSelect`](crate::MultiSelect), check or uncheck it.
    pub fn choose(&mut self, path: &str, label: &str) -> Result<(), String> {
        let root = self.find(path)?;
        let view = self.screen().view();
        let (look, enabled, index) = match view.find(path).map(|v| &v.element) {
            Some(Element::Select(c)) => (
                c.look,
                c.enabled && c.on_change.is_some(),
                c.labels.iter().position(|l| l == label),
            ),
            Some(Element::MultiSelect(m)) => {
                let index = m.labels.iter().position(|l| l == label);
                let Some(index) = index else {
                    return Err(format!("`{path}` has no option {label:?}"));
                };
                if !m.live() {
                    return Err(format!("`{path}` can't be changed: it is disabled"));
                }
                let key = m.keys[index].clone();
                return self.choose_multi(path, label, root, &key);
            }
            Some(Element::ComboBox(c)) => {
                let index = c.labels.iter().position(|l| l == label);
                let Some(index) = index else {
                    return Err(format!("`{path}` has no option {label:?}"));
                };
                if !c.live() {
                    return Err(format!("`{path}` can't be changed: it is disabled"));
                }
                return self.choose_combo(path, label, root, index);
            }
            // An inspector's choice: its options count from 1.
            Some(Element::Property(p)) => match &p.kind {
                crate::element::PropKind::Choice(labels) => {
                    let index = labels.iter().position(|l| l == label);
                    let Some(index) = index else {
                        return Err(format!("`{path}` has no option {label:?}"));
                    };
                    if !p.enabled || p.readonly {
                        return Err(format!("`{path}` can't be changed: it is disabled"));
                    }
                    if !request_focus(self.app.world_mut(), root) {
                        return Err(format!("`{path}` can't be opened"));
                    }
                    self.keys(vec![KeyEvent::named(NamedKey::Enter, Modifiers::new())]);
                    let id = OptionId(index as u64 + 1);
                    let option = SelectionHandle { root }.option(self.app.world(), id);
                    return self.pick_option(path, label, option);
                }
                _ => return Err(format!("`{path}` is not a choice")),
            },
            Some(Element::Tabs(_)) => {
                let tab = format!("{path}/{}", self.tab_named(path, label)?);
                return self.press(&tab);
            }
            Some(Element::Sidebar(bar)) => {
                let mut row = None;
                crate::element::for_each_item(&bar.slots, &mut |at, item| {
                    if row.is_none() && item.label == label {
                        row = Some(at);
                    }
                });
                let row = row.ok_or_else(|| format!("`{path}` has no row {label:?}"))?;
                let row = match path {
                    "" => row,
                    path => format!("{path}/{row}"),
                };
                return self.press(&row);
            }
            _ => {
                return Err(format!(
                    "`{path}` is not a select, multiple choice, combo box, radio group, segmented control, tabs or sidebar"
                ))
            }
        };
        let Some(index) = index else {
            return Err(format!("`{path}` has no option {label:?}"));
        };
        if !enabled {
            return Err(format!("`{path}` can't be changed: it is disabled"));
        }
        let id = OptionId(index as u64);
        let option = match look {
            Look::Popup => {
                if !request_focus(self.app.world_mut(), root) {
                    return Err(format!("`{path}` can't be opened"));
                }
                self.keys(vec![KeyEvent::named(NamedKey::Enter, Modifiers::new())]);
                SelectionHandle { root }.option(self.app.world(), id)
            }
            Look::Radio => RadioHandle { root }
                .option(self.app.world(), id)
                .ok()
                .flatten(),
            Look::Segmented => SegmentedHandle { root }
                .option(self.app.world(), id)
                .ok()
                .flatten(),
        };
        self.pick_option(path, label, option)
    }

    /// Pick the option at `index`, labelled `label`, in the combo box
    /// whose field is `field`, as a user would: put its label in the field,
    /// which leaves it among the matches, arrow down to it and press Enter.
    fn choose_combo(
        &mut self,
        path: &str,
        label: &str,
        field: rndr_core::Entity,
        index: usize,
    ) -> Result<(), String> {
        let world = self.app.world();
        let handle = world
            .get::<rndr_core::Parent>(field)
            .and_then(|p| world.get::<crate::mount::ComboOf>(p.entity))
            .map(|c| c.0)
            .ok_or_else(|| format!("`{path}` is not a combo box"))?;
        if !request_focus(self.app.world_mut(), field) {
            return Err(format!("`{path}` can't be opened"));
        }
        rndr_core::replace_field_text(self.app.world_mut(), field, label);
        self.frame();
        handle.open(self.app.world_mut());
        self.frame();
        let list = rndr_ui::collections::VirtualViewHandle { root: handle.list };
        let id = rndr_ui::collections::ItemId(index as u64);
        let down = KeyEvent::named(NamedKey::ArrowDown, Modifiers::new());
        for _ in 0..list.len(self.app.world()) {
            if list.active(self.app.world()) == Some(id) {
                break;
            }
            self.keys(vec![down.clone()]);
        }
        if list.active(self.app.world()) != Some(id) {
            return Err(format!("{label:?} in `{path}` is not on screen"));
        }
        self.keys(vec![KeyEvent::named(NamedKey::Enter, Modifiers::new())]);
        // The pick is reported the frame after.
        self.frame();
        Ok(())
    }

    /// Check or uncheck the option keyed `key`, labelled `label`, in the
    /// multiple choice whose button is `root`, as a user would: open its
    /// list unless it is open, click the option, and click away.
    fn choose_multi(
        &mut self,
        path: &str,
        label: &str,
        root: rndr_core::Entity,
        key: &crate::tree::Key,
    ) -> Result<(), String> {
        let handle = SelectionHandle { root };
        let id = self
            .app
            .world()
            .get::<crate::mount::MultiIds>(root)
            .and_then(|ids| ids.get(key))
            .ok_or_else(|| format!("`{path}` is not a multiple choice"))?;
        let open = handle
            .popup(self.app.world())
            .is_some_and(|p| !self.app.world().has::<rndr_core::Hidden>(p));
        if !open {
            if !request_focus(self.app.world_mut(), root) {
                return Err(format!("`{path}` can't be opened"));
            }
            self.keys(vec![KeyEvent::named(NamedKey::Enter, Modifiers::new())]);
        }
        let option = handle.option(self.app.world(), id);
        self.pick_option(path, label, option)?;
        handle.close(self.app.world_mut());
        self.frame();
        Ok(())
    }

    /// Press `option`, the one labelled `label` in the choice at `path`.
    fn pick_option(
        &mut self,
        path: &str,
        label: &str,
        option: Option<rndr_core::Entity>,
    ) -> Result<(), String> {
        let option = option.ok_or_else(|| format!("{label:?} in `{path}` is not on screen"))?;
        // A click focuses the option it lands on.
        request_focus(self.app.world_mut(), option);
        match try_activate(self.app.world_mut(), option) {
            ActivationResult::Accepted => {
                self.frame();
                Ok(())
            }
            other => Err(format!("{label:?} in `{path}` can't be picked: {other:?}")),
        }
    }

    /// The name of the tab labelled `label` in the tabs at `path`.
    fn tab_named(&self, path: &str, label: &str) -> Result<&'static str, String> {
        let view = self.screen().view();
        let Some(Element::Tabs(tabs)) = view.find(path).map(|v| &v.element) else {
            return Err(format!("`{path}` is not tabs"));
        };
        tabs.slots
            .iter()
            .find(|slot| match &slot.content {
                crate::tree::Content::One(view) => {
                    matches!(&view.element, Element::Tab(tab) if tab.label == label)
                }
                crate::tree::Content::Rows(_) => false,
            })
            .map(|slot| slot.name)
            .ok_or_else(|| format!("`{path}` has no tab {label:?}"))
    }

    /// Move the slider at `path` to `value`, as a screen reader would.
    pub fn set(&mut self, path: &str, value: f64) -> Result<(), String> {
        let target = self.find(path)?;
        let command = AccessCommand::SetValue {
            entity: target,
            value: value.to_string(),
        };
        match try_apply_access(self.app.world_mut(), command) {
            AccessCommandResult::Applied => {
                self.frame();
                Ok(())
            }
            _ => Err(format!(
                "`{path}` can't be set: it is disabled or not a slider"
            )),
        }
    }

    /// Focus the field at `path` and type `text` at its caret.
    pub fn type_text(&mut self, path: &str, text: &str) -> Result<(), String> {
        let field = self.find(path)?;
        let world = self.app.world();
        if !world.has::<rndr_core::TextField>(field) && !world.has::<rndr_core::Editor>(field) {
            return Err(format!("`{path}` is not a text field"));
        }
        self.app.world_mut().insert_resource(Focus {
            entity: Some(field),
        });
        let editor = self.app.world().has::<rndr_core::Editor>(field);
        let keys = text
            .chars()
            .map(|c| KeyEvent::character(c, Modifiers::new()));
        self.keys(keys.collect());
        // A source editor's document says what changed a frame later.
        if editor {
            self.frame();
        }
        Ok(())
    }

    /// Press a key, such as `enter`, `tab`, `left` or `shift+tab`, where
    /// focus is, and let it go a frame later, as a keyboard does: some
    /// keys, such as space on a check box, act when they are let go.
    /// `+` joins keys, and a trailing one is the key itself: `+`, `Mod++`.
    pub fn key(&mut self, combo: &str) -> Result<(), String> {
        let platform = rndr_core::platform_of(self.app.world());
        let event = parse_key(combo, platform)?;
        self.keys(vec![event.clone()]);
        self.keys(vec![event.released()]);
        Ok(())
    }

    /// Press a key and keep it down, as in a game, until [`Self::release`].
    pub fn hold(&mut self, combo: &str) -> Result<(), String> {
        let platform = rndr_core::platform_of(self.app.world());
        self.keys(vec![parse_key(combo, platform)?]);
        Ok(())
    }

    /// Let go of a key that [`Self::hold`] pressed.
    pub fn release(&mut self, combo: &str) -> Result<(), String> {
        let platform = rndr_core::platform_of(self.app.world());
        self.keys(vec![parse_key(combo, platform)?.released()]);
        Ok(())
    }

    fn keys(&mut self, keys: Vec<KeyEvent>) {
        if let Some(input) = self.app.world_mut().resource_mut::<Input>() {
            input.keys = keys;
        }
        self.frame();
    }

    /// The view as an outline, with each node's place on screen, then
    /// anything that could not be mounted.
    pub fn tree(&self) -> String {
        let world = self.app.world();
        let view = self.screen().view();
        let lines = view.lines();
        let mut out = render(&lines, |path| {
            let rect = world.get::<Rect>(surface::entity::<C>(world, path)?)?;
            let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
            let mut at = format!("@{x},{y} {w}x{h}");
            // A spacer is meant to be thin across; anything else has no room.
            let spacer = matches!(
                view.find(path).map(|v| &v.element),
                Some(Element::Spacer(_))
            );
            if (w <= 0.0 || h <= 0.0) && !spacer {
                at.push_str(" (empty)");
            }
            Some(at)
        });
        for problem in surface::problems::<C>(world) {
            out.push_str(&format!("! {}: {:?}\n", problem.path, problem.error));
        }
        out
    }

    /// Run a script, one command per line. Text a command prints, such as
    /// `tree`, is returned. `#` starts a comment.
    ///
    /// | Command | Does |
    /// | --- | --- |
    /// | `press PATH` | Clicks a button, checkbox or switch, or picks a menu item, opening its menus |
    /// | `rightclick PATH` | Right-clicks the middle of `PATH`, opening the context menu around it |
    /// | `point PATH` / `point away` | Rests the pointer on `PATH` without pressing / takes it off the screen |
    /// | `hover PATH FILE ..` / `hover off` | Drags files from the desktop over `PATH` / away |
    /// | `drop PATH FILE ..` | Drags files from the desktop onto `PATH` and lets go |
    /// | `drag PATH before\|after\|into PATH` | Drags a list row or tree node onto another with the pointer |
    /// | `drag PATH X,Y ..` | Drags on a canvas or slider, in points from its top left |
    /// | `set PATH NUMBER` | Moves a slider, as a screen reader would |
    /// | `choose PATH LABEL` | Opens a select and picks the option with that label |
    /// | `type PATH TEXT` | Focuses a field and types the rest of the line |
    /// | `key COMBO` | `enter`, `escape`, `tab`, `shift+tab`, `left`, `mod+s`, `shift+f10`, … |
    /// | `hold COMBO` / `release COMBO` | Keeps a key down, as in a game / lets it go |
    /// | `wait MS` | Lets time pass, such as for a fade |
    /// | `settle` | Runs until what `handle` asked for has come back |
    /// | `file PATH` / `file cancel` | Answers the open or save dialog the screen asked for |
    /// | `clipboard TEXT` | Puts text on the clipboard |
    /// | `expect clipboard TEXT` | Fails unless the clipboard holds TEXT |
    /// | `expect focus PATH` | Fails unless PATH has keyboard focus |
    /// | `tree` | Prints [`Self::tree`] |
    /// | `expect PATH [TEXT]` | Fails unless `PATH` is on screen and its line has `TEXT` |
    /// | `gone PATH` | Fails if `PATH` is on screen |
    ///
    /// `snap PATH` is taken by the window shell, which can draw.
    pub fn run(&mut self, script: &str) -> Result<String, ScriptError> {
        self.run_with(script, &mut |_, _| {
            Err("`snap` needs the `desktop` feature".into())
        })
    }

    /// [`Self::run`], with `snap` handled by `snap(app, path)`.
    pub fn run_with(
        &mut self,
        script: &str,
        snap: &mut dyn FnMut(&mut Self, &str) -> Result<(), String>,
    ) -> Result<String, ScriptError> {
        let mut out = String::new();
        for (index, line) in script.lines().enumerate() {
            let line = line.split(" #").next().unwrap_or_default().trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
            let rest = rest.trim();
            let done = match command {
                "press" => self.press(rest),
                "choose" => match rest.split_once(' ') {
                    Some((path, label)) => self.choose(path, unquote(label.trim())),
                    None => Err("write `choose PATH LABEL`".into()),
                },
                "set" => match rest.split_once(' ') {
                    Some((path, value)) => match value.trim().parse() {
                        Ok(value) => self.set(path, value),
                        Err(_) => Err(format!("`{}` is not a number", value.trim())),
                    },
                    None => Err("write `set PATH NUMBER`".into()),
                },
                "type" => match rest.split_once(' ') {
                    Some((path, text)) => self.type_text(path, unquote(text)),
                    None => Err("write `type PATH TEXT`".into()),
                },
                "key" => self.key(rest),
                "hold" => self.hold(rest),
                "release" => self.release(rest),
                "rightclick" => self.find(rest).map(|target| self.right_click(target)),
                "point" if rest == "away" => {
                    self.point_away();
                    Ok(())
                }
                "point" => self.point(rest),
                "hover" if rest == "off" => {
                    self.leave_files();
                    Ok(())
                }
                "hover" | "drop" => match rest.split_once(' ') {
                    Some((path, files)) => {
                        let files: Vec<&str> = files.split_whitespace().collect();
                        if command == "hover" {
                            self.hover_files(path, &files)
                        } else {
                            self.drop_files(path, &files)
                        }
                    }
                    None => Err(format!("write `{command} PATH FILE ..`")),
                },
                "drag" => {
                    let words: Vec<&str> = rest.split_whitespace().collect();
                    let place = match words.get(1) {
                        Some(&"before") => Some(Place::Before),
                        Some(&"after") => Some(Place::After),
                        Some(&"into") => Some(Place::Into),
                        _ => None,
                    };
                    let side = match words.get(1) {
                        Some(&"left") => Some(Side::Left),
                        Some(&"right") => Some(Side::Right),
                        Some(&"above") => Some(Side::Above),
                        Some(&"below") => Some(Side::Below),
                        _ => None,
                    };
                    let points = words.iter().skip(1).map(|w| parse_point(w));
                    let points = points.collect::<Option<Vec<_>>>().unwrap_or_default();
                    match (words.as_slice(), place, side) {
                        ([on, ..], None, None) if !points.is_empty() => self.drag_on(on, &points),
                        ([from, _, onto], Some(place), _) => self.drag(from, place, onto),
                        ([from, _, onto], _, Some(side)) => self.split(from, side, onto),
                        _ => Err(
                            "write `drag PATH before|after|into|left|right|above|below PATH`, or points on a canvas or slider, such as `drag chart 10,20 60,20`"
                                .into(),
                        ),
                    }
                }
                "wait" => match rest.parse() {
                    Ok(ms) => {
                        self.wait(ms);
                        Ok(())
                    }
                    Err(_) => Err(format!("`{rest}` is not a number of milliseconds")),
                },
                "settle" => self.settle(),
                "file" => match unquote(rest) {
                    "" => Err("write `file PATH` or `file cancel`".into()),
                    "cancel" => self.choose_file(None).map(drop),
                    path => self.choose_file(Some(Path::new(path))).map(drop),
                },
                "clipboard" => {
                    self.set_clipboard(unquote(rest));
                    Ok(())
                }
                "tree" => {
                    out.push_str(&self.tree());
                    Ok(())
                }
                "expect" => self.expect(rest),
                "gone" => match surface::entity::<C>(self.app.world(), rest) {
                    Some(_) => Err(format!("`{rest}` is still on screen")),
                    None => Ok(()),
                },
                "snap" => snap(self, rest),
                other => Err(format!(
                    "no command `{other}`; use press, rightclick, point, drag, set, choose, type, key, hold, release, wait, settle, clipboard, tree, expect, gone or snap"
                )),
            };
            done.map_err(|message| ScriptError {
                line: index + 1,
                command: line.to_owned(),
                message,
            })?;
        }
        Ok(out)
    }

    fn expect(&self, rest: &str) -> Result<(), String> {
        if let Some(text) = rest.strip_prefix("clipboard ") {
            let (want, have) = (unquote(text), self.clipboard());
            return match want == have {
                true => Ok(()),
                false => Err(format!("the clipboard holds {have:?}, not {want:?}")),
            };
        }
        if let Some(path) = rest.strip_prefix("focus ") {
            return match self.focused() {
                Some(have) if have == path => Ok(()),
                Some(have) => Err(format!("`{have}` has focus, not `{path}`")),
                None => Err(format!("nothing on screen has focus, not `{path}`")),
            };
        }
        let (path, text) = match rest.split_once(' ') {
            Some((path, text)) => (path, Some(unquote(text.trim()))),
            None => (rest, None),
        };
        self.find(path)?;
        let lines = self.screen().view().lines();
        let line = lines.iter().find(|line| line.path == path);
        let shown = line.map(|line| line.text.as_str()).unwrap_or_default();
        match text {
            Some(text) if !shown.contains(text) => Err(format!(
                "`{path}` is `{shown}`, which does not contain `{text}`"
            )),
            _ => Ok(()),
        }
    }

    fn find(&self, path: &str) -> Result<Entity, String> {
        if let Some(entity) = surface::entity::<C>(self.app.world(), path) {
            return Ok(entity);
        }
        let all = paths::<C>(self.app.world());
        // What is one level below the deepest part of `path` that has anything.
        let mut parent = path;
        let near = loop {
            parent = parent.rsplit_once('/').map_or("", |(p, _)| p);
            let prefix = if parent.is_empty() {
                String::new()
            } else {
                format!("{parent}/")
            };
            let mut near: Vec<String> = Vec::new();
            for under in all.iter().filter_map(|p| p.strip_prefix(prefix.as_str())) {
                let (next, deeper) = match under.split_once('/') {
                    Some((next, _)) => (next, true),
                    None => (under, false),
                };
                let full = format!("{prefix}{next}");
                // A list has no entity of its own; `…` says there is more below.
                let shown = if deeper && !all.contains(&full) {
                    format!("{full}/…")
                } else {
                    full
                };
                if !next.is_empty() && !near.contains(&shown) {
                    near.push(shown);
                }
            }
            if !near.is_empty() || parent.is_empty() {
                break near;
            }
        };
        let mut near: Vec<&str> = near.iter().map(String::as_str).take(12).collect();
        if near.is_empty() {
            near.push("nothing");
        }
        Err(format!("nothing at `{path}`; there is {}", near.join(", ")))
    }
}

/// A script line that failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    /// Counted from 1.
    pub line: usize,
    /// The line as written.
    pub command: String,
    /// What went wrong and what to try.
    pub message: String,
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "line {}: `{}`: {}",
            self.line, self.command, self.message
        )
    }
}

impl std::error::Error for ScriptError {}

fn unquote(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text)
}

fn parse_point(text: &str) -> Option<[f32; 2]> {
    let (x, y) = text.split_once(',')?;
    Some([x.parse().ok()?, y.parse().ok()?])
}

/// `mod` is Cmd on macOS and Ctrl elsewhere, as in a shortcut.
fn parse_key(combo: &str, platform: rndr_core::Platform) -> Result<KeyEvent, String> {
    let mut modifiers = Modifiers::new();
    // A trailing `+` is the key itself: `+`, or `Mod++`.
    let (combo, plus) = match combo.trim().strip_suffix('+') {
        Some(rest) if rest.is_empty() || rest.ends_with('+') => (rest.trim_end_matches('+'), true),
        _ => (combo, false),
    };
    let mut parts: Vec<&str> = combo
        .split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty() || !plus)
        .collect();
    let key = if plus {
        "+"
    } else {
        parts.pop().unwrap_or_default()
    };
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "shift" => modifiers.shift = true,
            "mod" if platform.primary_is_super() => modifiers.super_key = true,
            "mod" => modifiers.ctrl = true,
            "ctrl" | "control" => modifiers.ctrl = true,
            "alt" | "option" => modifiers.alt = true,
            "cmd" | "super" | "meta" => modifiers.super_key = true,
            other => {
                return Err(format!(
                    "`{other}` is not a modifier; use shift, ctrl, alt or cmd"
                ))
            }
        }
    }
    let named = match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => NamedKey::Enter,
        "escape" | "esc" => NamedKey::Escape,
        "tab" => NamedKey::Tab,
        "backspace" => NamedKey::Backspace,
        "delete" => NamedKey::Delete,
        "left" => NamedKey::ArrowLeft,
        "right" => NamedKey::ArrowRight,
        "up" => NamedKey::ArrowUp,
        "down" => NamedKey::ArrowDown,
        "home" => NamedKey::Home,
        "end" => NamedKey::End,
        "pageup" => NamedKey::PageUp,
        "pagedown" => NamedKey::PageDown,
        "space" => NamedKey::Space,
        "menu" => NamedKey::ContextMenu,
        f if f.len() > 1
            && f.starts_with('f')
            && f[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) =>
        {
            NamedKey::F(f[1..].parse().unwrap())
        }
        _ => {
            let mut chars = key.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) => Ok(KeyEvent::character(c, modifiers)),
                _ => Err(format!(
                    "no key `{key}`; use enter, escape, tab, backspace, delete, left, right, up, down, home, end, pageup, pagedown, space, menu, f1 to f24 or one character"
                )),
            };
        }
    };
    Ok(KeyEvent::named(named, modifiers))
}

/// Whether the item at `path` is a command in a palette.
fn in_palette<A>(view: &View<A>, path: &str) -> bool {
    let mut end = path.rfind('/');
    while let Some(at) = end {
        if let Some(Element::Palette(_)) = view.find(&path[..at]).map(|v| &v.element) {
            return true;
        }
        end = path[..at].rfind('/');
    }
    false
}
