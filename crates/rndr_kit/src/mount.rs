//! Keeps a [`View`] on screen: entities that stay are updated in place, new
//! ones are mounted, and removed ones fade out before core despawns them.
//!
//! A node keeps its entity while its path and element stay the same: its
//! name in the container, or its key in a `for`. Buttons and checkboxes are
//! `rndr_ui` widgets mounted under a stable [`UiId`]; a text field is core's
//! own, so its draft, caret, IME and undo stay with core.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rndr_core::motion::{self, Anim, Curve, Easing, LayoutMotion, Transition};
use rndr_core::{
    children_of, replace_field_text, set_parent, CapturesKeys, Children, ContextTarget, Entity,
    Focusable, Label, Layout, Opacity, Placeholder, Platform, Radius, Semantics, Size,
    TextField as CoreField, TextOverflow, TextStyle, World,
};
use rndr_ui::collections::{Item, ItemId};
use rndr_ui::controls::{Button as UiButton, ButtonProps, HostIntent};
use rndr_ui::data::ColumnId;
use rndr_ui::desktop::{
    ProgressBar, RadioGroup, SegmentedControl, Spinner as UiSpinner, Switch as UiSwitch,
    TextArea as UiTextArea, TextAreaProps,
};
use rndr_ui::inputs::{
    NumberField as UiNumber, NumberProps, NumberRange, Slider as UiSlider, SliderProps,
    Toast as UiToast, ToastProps, Tooltip as UiTooltip, TooltipHandle,
};
use rndr_ui::menu::{MenuEntry, MenuItem as UiMenuItem};
use rndr_ui::overlays::{Dialog as UiDialog, OverlayHandle};
use rndr_ui::selection::{
    Checkbox as UiCheckbox, OptionId, SelectOption, SelectionProps, SingleSelect,
};
use rndr_ui::tabs::{TabId, TabSpec, TabStrip, TabStripProps};
use rndr_ui::{Corner, Space, Token, Typography, UiError, UiId, UiRecipe, UiStyle, UiTheme};

use crate::element::{
    Button, Checkbox, Choice, ContextMenu, Element, Look, Menu, PageTransition, Send, Slider,
    Stack, Switch, Text, TextField, Toast,
};
use crate::keys::Wanted;
use crate::style::Style;
use crate::tree::{Content, Key, Slot as TreeSlot, View};

mod accordion;
mod calendar;
mod canvas;
mod code;
mod combo;
mod composer;
mod conversation;
mod display;
mod drop_zone;
mod flip;
mod inspector;
mod menubar;
mod month;
mod palette;
mod panes;
mod pickers;
mod range;
mod search;
mod settings;
mod surfaces;
mod tree_view;
mod workspace;
mod zoom;

pub(crate) use calendar::{dragged as calendar_dragged, picked as calendar_picked};
pub(crate) use canvas::Pointing;
pub(crate) use combo::{ComboOf, ComboRoute};
pub(crate) use flip::{turn_flaps, turn_sheets};
pub(crate) use menubar::AppItem;
pub(crate) use search::{FindCancel, FindRoute, MultiIds, MultiRoute};
pub(crate) use tree_view::{node_id, TreeRoute};

pub(crate) use palette::{give_back as palette_closed, open as open_palette, PaletteOf};

/// How a removed node leaves.
const EXIT: Transition = Transition::fade();
/// How a node added after the first mount arrives.
const ENTER: Transition = Transition::fade();
/// How a pushed page arrives, and a popped one leaves.
const PUSH: Transition = Transition::slide(48.0, 0.0);
/// How the page under a popped one comes back.
const REVEAL: Transition = Transition::slide(-16.0, 0.0);
/// How rows glide when their neighbours come and go.
const GLIDE: Anim = Anim::new(Curve::tween(0.2, Easing::EaseInOut));
/// Ids handed to `rndr_ui`, kept away from small numbers an app might use.
const FIRST_ID: u64 = 0x6b69_7400_0000_0000;

/// What an entity sends.
#[derive(Clone)]
pub(crate) enum Route<A> {
    Press(A),
    Field {
        change: Option<Send<String, A>>,
        submit: Option<Send<String, A>>,
    },
    /// A find bar's field: its query, Enter and Escape.
    Find(FindRoute<A>),
    /// A multiple choice: the set it asks for, by its options' ids.
    Multi(MultiRoute<A>),
    Check(Send<bool, A>),
    Slide {
        change: Send<f64, A>,
        release: Option<A>,
    },
    /// A canvas that hears the pointer.
    Pointer(Send<crate::element::PointerEvent, A>),
    /// A two-handle slider: what hears both ends.
    Range(Send<(f64, f64), A>),
    /// A month picker's month, which picks it in the year shown there.
    Month {
        host: Entity,
        send: Send<rndr_ui::CalendarDate, A>,
    },
    /// A month picker's button to the year before (-1) or after (1).
    MonthNav {
        host: Entity,
        step: i32,
    },
    Choose(Send<usize, Option<A>>),
    /// A combo box: its picks, by place, and its text.
    Combo(ComboRoute<A>),
    List(crate::list::ListRoute<A>),
    /// A table whose headers ask for a sort, by column id.
    Sort {
        send: Send<crate::element::Sort, A>,
        columns: Vec<(rndr_ui::data::ColumnId, &'static str)>,
    },
    Tabs {
        send: Send<usize, Option<A>>,
        ids: Vec<TabId>,
        shown: usize,
    },
    /// An accordion: what each section's header sends.
    Accordion(accordion::Toggles<A>),
    /// A composer: what hears a sent draft.
    Composer(Send<String, A>),
    /// A split's sash, and the share the view asked for, which is not sent
    /// back to it.
    Resize {
        send: Send<f64, A>,
        ratio: f64,
    },
    Dialog(Option<A>),
    /// A sheet: whether the view has it open, and what asks to close it.
    Sheet {
        sheet: rndr_ui::sheet::SheetHandle,
        open: bool,
        close: Option<A>,
    },
    /// A toolbar's host, which gives the toolbar its width.
    Toolbar,
    /// A toast: undo sends `undo` then `close`; any other going sends `close`.
    Toast {
        undo: Option<A>,
        close: Option<A>,
    },
    /// A button that opens `entries`; a picked item sends `picks[id]`.
    Menu {
        entries: Rc<[MenuEntry]>,
        picks: HashMap<u64, A>,
    },
    /// A shortcut recorder, the keys the view gave it, and what hears new
    /// ones and a clear.
    Recorder {
        keys: Option<String>,
        change: Option<Send<String, A>>,
        clear: Option<A>,
    },
    /// An outline tree.
    Tree(TreeRoute<A>),
    /// A command palette; a picked command sends `picks[id]`.
    Palette {
        handle: rndr_ui::palette::PaletteHandle,
        picks: HashMap<u64, A>,
    },
    /// A zone that takes dropped files.
    Drop(drop_zone::DropRoute<A>),
    /// Documents in tabbed panes.
    Workspace(workspace::WorkspaceRoute<A>),
    /// A source editor, and what hears its text.
    Code {
        doc: rndr_core::editing::DocumentId,
        send: Option<Send<String, A>>,
    },
    /// A diff, which moves between its changes by keyboard.
    Diff,
    /// A date picker's month, and the day the view chose.
    Date {
        send: Option<Send<rndr_ui::CalendarDate, A>>,
        selected: Option<rndr_ui::CalendarDate>,
    },
    /// A date picker's button to the month before or after.
    DateNav {
        host: Entity,
        step: i32,
    },
    /// A month view or hour grid, and what hears its picks and drags.
    Calendar(calendar::CalendarRoute<A>),
    /// A calendar's button to the dates before (-1), after (1), or today (0).
    CalendarNav {
        host: Entity,
        step: i32,
        send: Option<Send<rndr_ui::CalendarDate, A>>,
    },
    /// What each property of an inspector sends when committed.
    Inspector(inspector::Commits<A>),
    /// An image viewer, and what hears where it looks.
    Zoom {
        change: Option<Send<rndr_ui::ZoomPan, A>>,
        commit: Option<Send<rndr_ui::ZoomPan, A>>,
    },
    /// A colour picker or well.
    Color {
        change: Option<Send<rndr_core::Color, A>>,
        commit: Option<Send<rndr_core::Color, A>>,
    },
}

/// A widget that could not be mounted, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Where it is in the view, as [`View::find`] takes it.
    pub path: String,
    /// What `rndr_ui` refused.
    pub error: UiError,
}

/// The mounted copy of one view.
pub(crate) struct Tree<A> {
    root: Option<Node>,
    next_id: u64,
    pub routes: HashMap<Entity, Route<A>>,
    paths: HashMap<String, Entity>,
    /// The part of a composite node that a path names, by the node's entity.
    targets: HashMap<Entity, Entity>,
    /// Calendar events by path: their calendar and id, as their bars are
    /// built after the calendar is mounted.
    calendar_events: HashMap<String, (calendar::CalendarHandle, u64)>,
    /// What the pointer is in the middle of on this screen.
    pub pointing: Pointing,
    pub problems: Vec<Problem>,
    mounted_once: bool,
    /// Tooltips on screen, by the entity they describe.
    tips: HashMap<Entity, TooltipHandle>,
    /// Shortcuts the view asks for while it is being synced, by path.
    wanted: Vec<(String, Wanted)>,
    /// This tree's bindings in the world's keymap.
    bound: Vec<String>,
    /// A list row's tree, which binds no keys: every row would want them.
    row: bool,
    /// What had focus in each page when another page covered it.
    covered: HashMap<Entity, Entity>,
    /// The form being mounted, if any: what its fields' Enter sends.
    form: Option<FormScope<A>>,
    /// What submits a form: its button and its fields, to the form.
    submits: HashMap<Entity, Entity>,
    /// Each form's fields with errors, in view order.
    form_errors: HashMap<Entity, Vec<Entity>>,
    /// The cells of each table, by the id it was mounted under.
    tables: HashMap<u64, Cells<A>>,
    /// Last sync's tables, while this one mounts them again.
    carried_tables: HashMap<u64, Cells<A>>,
    /// What each item of the native menu bar sends, by its id there.
    pub app_picks: HashMap<rndr_core::TrayItemId, A>,
    /// The native menu bar's items, by path.
    app_items: HashMap<String, AppItem>,
    /// Whether this sync gave the platform a menu bar, and the last did.
    app_bar: bool,
    had_app_bar: bool,
    /// The palette this sync mounted, waiting for the menu bar's commands.
    palette: Option<palette::Pending<A>>,
    /// The menu bar's items, for a palette.
    bar_commands: Vec<palette::Command<A>>,
    /// Trees' branches, by path: which are open, kept from sync to sync.
    open: HashMap<String, tree_view::Open>,
    /// Last sync's, while this one takes over the branches still in view.
    old_open: HashMap<String, tree_view::Open>,
    /// Files being dragged over the window, and the zone they are over.
    over: Option<drop_zone::Over>,
    /// Where each workspace's documents are, by path, kept from sync to sync.
    layouts: HashMap<String, workspace::Arrangement>,
    /// Last sync's, while this one takes over the workspaces still in view.
    old_layouts: HashMap<String, workspace::Arrangement>,
    /// Each document's content, by its tab.
    doc_views: HashMap<Entity, Entity>,
    /// The workspace and tab each document's tab and content belong to.
    doc_owners: HashMap<Entity, (String, rndr_ui::tabs::TabId)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    DropZone,
    Workspace,
    CodeEditor,
    Diff,
    DatePicker,
    MonthView,
    HourGrid,
    ColorPicker,
    ColorWell,
    Inspector,
    Avatar,
    Avatars,
    Conversation,
    ImageZoom,
    Table,
    TableColumn,
    Form,
    Pages,
    Page,
    Column,
    Row,
    Text,
    Button,
    TextField,
    SearchField,
    FindBar,
    MultiSelect,
    Checkbox,
    Scroll,
    Switch,
    Slider,
    Range,
    MonthPicker,
    Canvas,
    Number,
    Select,
    ComboBox,
    Radio,
    Segmented,
    Divider,
    Spacer,
    Image,
    Badge,
    Keybind,
    HoverCard,
    List,
    Progress,
    Spinner,
    Ring,
    Skeleton,
    Rolling,
    FlipCard,
    SplitFlap,
    TextArea,
    Tabs,
    Tab,
    Accordion,
    Composer,
    Dialog,
    Card,
    Callout,
    Sheet,
    Toolbar,
    IconButton,
    Toast,
    Menu,
    ContextMenu,
    Shortcut,
    SettingsSection,
    SettingsRow,
    NavigationRow,
    ShortcutRecorder,
    MenuItem,
    Sidebar,
    SidebarSection,
    SidebarItem,
    /// Side by side; `rndr_ui` can't turn a split, so the other way is
    /// another kind.
    Split,
    SplitDown,
    MenuBar,
    Palette,
    Tree,
    /// A tree's node outside a tree, which is refused.
    TreeNode,
}

struct Node {
    entity: Entity,
    kind: Kind,
    id: UiId,
    style: Style,
    slots: Vec<(&'static str, Slot)>,
}

enum Slot {
    One(Node),
    Rows(Vec<(Key, Node)>),
}

impl<A> Tree<A> {
    pub fn new() -> Self {
        Self {
            root: None,
            next_id: FIRST_ID,
            routes: HashMap::new(),
            paths: HashMap::new(),
            targets: HashMap::new(),
            calendar_events: HashMap::new(),
            pointing: Pointing::default(),
            problems: Vec::new(),
            mounted_once: false,
            tips: HashMap::new(),
            wanted: Vec::new(),
            bound: Vec::new(),
            row: false,
            covered: HashMap::new(),
            form: None,
            submits: HashMap::new(),
            form_errors: HashMap::new(),
            tables: HashMap::new(),
            carried_tables: HashMap::new(),
            app_picks: HashMap::new(),
            app_items: HashMap::new(),
            app_bar: false,
            had_app_bar: false,
            palette: None,
            bar_commands: Vec::new(),
            open: HashMap::new(),
            old_open: HashMap::new(),
            layouts: HashMap::new(),
            old_layouts: HashMap::new(),
            doc_views: HashMap::new(),
            doc_owners: HashMap::new(),
            over: None,
        }
    }

    /// The native menu bar's item at `path`, when there is one.
    pub fn app_item(&self, path: &str) -> Option<AppItem> {
        self.app_items.get(path).copied()
    }

    /// The tree of one list row.
    pub fn row() -> Self {
        Self {
            row: true,
            ..Self::new()
        }
    }

    /// Every path on screen.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.paths.keys().map(String::as_str)
    }

    /// The entity at `path`, when it is on screen.
    pub fn entity(&self, path: &str) -> Option<Entity> {
        self.paths.get(path).copied()
    }

    /// The bar of the calendar event at `path`, once it is laid out.
    pub fn calendar_event(&self, world: &World, path: &str) -> Option<Entity> {
        let (handle, id) = self.calendar_events.get(path)?;
        handle.event(world, *id)
    }

    /// The paths of calendar events in view.
    pub fn calendar_paths(&self) -> impl Iterator<Item = &str> {
        self.calendar_events.keys().map(String::as_str)
    }
}

impl<A: Clone + 'static> Tree<A> {
    /// Make the screen under `parent` match `view`.
    pub fn sync(&mut self, world: &mut World, parent: Entity, view: View<A>) {
        self.routes.clear();
        self.submits.clear();
        self.form_errors.clear();
        self.paths.clear();
        self.calendar_events.clear();
        self.problems.clear();
        self.app_items.clear();
        self.app_bar = false;
        self.palette = None;
        self.bar_commands.clear();
        // Branches that left the view forget whether they were open.
        self.old_open = std::mem::take(&mut self.open);
        // Workspaces that left the view forget their layouts.
        self.old_layouts = std::mem::take(&mut self.layouts);
        self.doc_views.clear();
        self.doc_owners.clear();
        let old = self.root.take();
        let old_tips = std::mem::take(&mut self.tips);
        // Each table mounted takes its cells back; the rest went with theirs.
        let old_tables = std::mem::take(&mut self.tables);
        self.carried_tables = old_tables;
        // Pages that went with a whole stack have nothing to give focus back to.
        self.covered.retain(|page, _| world.is_alive(*page));
        let mut path = String::new();
        // The parent is the app's; its other children keep their order.
        self.root = self.node(world, parent, old, view, &mut path, false);
        self.mounted_once = true;
        if !self.app_bar {
            self.app_picks.clear();
            // The bar left the view, so it leaves the window.
            if std::mem::take(&mut self.had_app_bar) {
                rndr_core::set_app_menu(world, rndr_core::tray::Menu::new());
            }
        }
        self.had_app_bar |= self.app_bar;
        self.finish_palette(world);
        self.carried_tables.clear();
        canvas::sweep(world);
        for (target, tip) in old_tips {
            if !self.tips.contains_key(&target) {
                // Stale when its target went first, taking the tip along.
                let _ = tip.detach(world);
            }
        }
        self.bind_keys(world);
    }

    /// The form that `entity` submits, when it is a form's button or one of
    /// its fields.
    pub(crate) fn submits(&self, entity: Entity) -> Option<Entity> {
        self.submits.get(&entity).copied()
    }

    /// After `forms` were submitted and the view synced, focus the first
    /// field with an error in the first of them that has one.
    pub(crate) fn focus_first_error(&self, world: &mut World, forms: &[Entity]) {
        let first = forms
            .iter()
            .filter_map(|form| self.form_errors.get(form)?.first())
            .find(|field| world.is_alive(**field));
        if let Some(field) = first {
            rndr_core::request_focus(world, *field);
        }
    }

    /// Put this sync's shortcuts in the keymap in place of the last ones.
    fn bind_keys(&mut self, world: &mut World) {
        let mut wanted = Vec::new();
        for (path, want) in std::mem::take(&mut self.wanted) {
            if wanted.iter().any(|w: &Wanted| w.strokes == want.strokes) {
                // The first one keeps them.
                self.problems.push(Problem {
                    path,
                    error: UiError::IdentityConflict,
                });
                continue;
            }
            wanted.push(want);
        }
        self.bound = crate::keys::install(world, &self.bound, wanted);
    }

    /// Ask for `keys` to press `entity`, or to pick `item` in its menu.
    fn want_keys(&mut self, path: &str, keys: &str, entity: Entity, item: Option<u64>) {
        match crate::keys::parse(keys) {
            Ok(_) if self.row => self.problems.push(Problem {
                path: path.to_string(),
                error: UiError::InvalidProps,
            }),
            Ok(strokes) => self.wanted.push((
                path.to_string(),
                Wanted {
                    strokes,
                    entity,
                    item,
                },
            )),
            Err(_) => self.problems.push(Problem {
                path: path.to_string(),
                error: UiError::InvalidProps,
            }),
        }
    }

    /// Take everything off screen at once.
    pub fn clear(&mut self, world: &mut World) {
        for (_, tip) in self.tips.drain() {
            let _ = tip.detach(world);
        }
        self.wanted.clear();
        self.covered.clear();
        self.bound = crate::keys::install(world, &self.bound, Vec::new());
        self.app_items.clear();
        self.app_picks.clear();
        self.over = None;
        if std::mem::take(&mut self.had_app_bar) {
            rndr_core::set_app_menu(world, rndr_core::tray::Menu::new());
        }
        if let Some(root) = self.root.take() {
            // Dialogs and palettes live outside the root's subtree.
            let mut stack = vec![&root];
            let mut dialogs = Vec::new();
            while let Some(node) = stack.pop() {
                if node.kind == Kind::Dialog {
                    dialogs.push(node.entity);
                }
                if node.kind == Kind::Palette {
                    drop_palette(world, node.entity);
                }
                for (_, slot) in &node.slots {
                    match slot {
                        Slot::One(n) => stack.push(n),
                        Slot::Rows(rows) => stack.extend(rows.iter().map(|(_, n)| n)),
                    }
                }
            }
            for root in dialogs {
                let _ = OverlayHandle { root }.destroy(world);
            }
            rndr_core::despawn(world, root.entity);
        }
        canvas::sweep(world);
        self.routes.clear();
        self.paths.clear();
        self.calendar_events.clear();
    }

    fn node(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Node>,
        view: View<A>,
        path: &mut String,
        row: bool,
    ) -> Option<Node> {
        let kind = kind(&view.element);
        let old = match old {
            Some(old) if old.kind == kind && world.is_alive(old.entity) => Some(old),
            Some(old) => {
                retire(world, old);
                None
            }
            None => None,
        };
        let (old, id, mut style, mut slots) = match old {
            Some(n) => (Some(n.entity), n.id, n.style, n.slots),
            None => {
                self.next_id += 1;
                (None, UiId(self.next_id), Style::new(), Vec::new())
            }
        };
        let mounted = match view.element {
            Element::Column(stack) | Element::Row(stack) | Element::Scroll(stack) => {
                let state = (&mut style, &mut slots);
                self.stack(world, parent, old, kind, state, stack, path)
            }
            Element::Text(text) => self.text(world, parent, old, &mut style, text),
            Element::Button(button) => self.button(world, parent, id, button, path),
            Element::TextField(field) => {
                let note = Note::under(Some(field.label.clone()), field.error.clone(), &field.help);
                self.noted(world, parent, old, note, |tree, world, wrapper, inner| {
                    tree.field(world, wrapper, inner, field)
                })
            }
            Element::SearchField(field) => self.search_field(world, parent, id, field, path),
            Element::FindBar(bar) => self.find_bar(world, parent, old, bar, path),
            Element::MultiSelect(multi) => {
                let note = Note::under(None, multi.note.error.clone(), &multi.note.help);
                self.noted(world, parent, old, note, |tree, world, wrapper, inner| {
                    tree.multi_select(world, wrapper, inner, id, multi)
                })
            }
            Element::Form(form) => {
                let state = (&mut style, &mut slots);
                self.form(world, parent, old, state, form, path)
            }
            Element::DropZone(zone) => {
                let state = (&mut style, &mut slots);
                self.drop_zone(world, parent, old, state, zone, path)
            }
            Element::Workspace(ws) => self.workspace(world, parent, old, id, &mut slots, ws, path),
            // A document goes in a workspace, which mounts it as a column.
            Element::Document(_) => Err(UiError::InvalidProps),
            Element::CodeEditor(code) => self.code_editor(world, parent, old, id, code),
            Element::Diff(diff) => self.diff(world, parent, old, id, diff),
            Element::DatePicker(date) => self.date_picker(world, parent, old, date, path),
            Element::MonthView(month) => self.month_view(world, parent, old, month, path),
            Element::HourGrid(grid) => self.hour_grid(world, parent, old, grid, path),
            // An event goes in a calendar, which mounts it.
            Element::CalendarEvent(_) => Err(UiError::InvalidProps),
            Element::ColorPicker(picker) => self.color_picker(world, parent, id, picker, path),
            Element::ColorWell(well) => self.color_well(world, parent, id, well, path),
            Element::Inspector(ins) => self.inspector(world, parent, old, id, ins, path),
            Element::Avatar(avatar) => self.avatar(world, parent, id, avatar),
            Element::Avatars(group) => self.avatars(world, parent, id, group),
            Element::Conversation(conv) => self.conversation(world, parent, id, conv, path),
            // A message goes in a conversation, which mounts it.
            Element::Message(_) => Err(UiError::InvalidProps),
            Element::ImageZoom(zoom) => self.image_zoom(world, parent, id, zoom),
            // Groups and properties go in an inspector, which mounts them.
            Element::Group(_) | Element::Property(_) => Err(UiError::InvalidProps),
            // These show their own labels, but a segmented control; only the
            // note is added.
            Element::Checkbox(check) => {
                let note = Note::under(None, check.note.error.clone(), &check.note.help);
                self.noted(world, parent, old, note, |tree, world, wrapper, _| {
                    tree.checkbox(world, wrapper, id, check)
                })
            }
            Element::Switch(switch) => {
                let note = Note::under(None, switch.note.error.clone(), &switch.note.help);
                self.noted(world, parent, old, note, |tree, world, wrapper, inner| {
                    tree.switch(world, wrapper, inner, id, switch)
                })
            }
            Element::Slider(slider) => {
                // A number field shows its note in its own message line.
                let note = Note {
                    own: slider.stepper,
                    ..Note::under(None, slider.note.error.clone(), &slider.note.help)
                };
                self.noted(world, parent, old, note, |tree, world, wrapper, _| {
                    tree.slider(world, wrapper, id, slider)
                })
            }
            Element::Canvas(canvas) => self.canvas(world, parent, old, canvas),
            Element::Range(range) => self.range(world, parent, id, range, path),
            Element::MonthPicker(picker) => self.month_picker(world, parent, old, picker, path),
            Element::Select(choice) => {
                // A segmented control shows no label of its own.
                let label = (choice.look == Look::Segmented).then(|| choice.label.clone());
                let note = Note::under(label, choice.note.error.clone(), &choice.note.help);
                self.noted(world, parent, old, note, |tree, world, wrapper, _| {
                    tree.select(world, wrapper, id, choice)
                })
            }
            Element::ComboBox(combo) => {
                // It shows no label of its own, like a text field.
                let label = Some(combo.label.clone());
                let note = Note::under(label, combo.note.error.clone(), &combo.note.help);
                self.noted(world, parent, old, note, |tree, world, wrapper, _| {
                    tree.combo_box(world, wrapper, id, combo)
                })
            }
            Element::Divider => divider(world, parent, old),
            Element::Spacer(size) => spacer(world, parent, old, size),
            Element::Image(image) => image_view(world, parent, old, image),
            Element::Badge(badge) => self.badge(world, parent, id, badge),
            Element::Keybind(keys) => self.keybind(world, parent, id, keys),
            Element::HoverCard(card) => self.hover_card(world, parent, old, &mut slots, card, path),
            Element::List(list) => self.list(world, parent, id, list, path),
            Element::Table(table) => self.table(world, parent, id, table, path),
            // A column goes in a table, which reads it there.
            Element::TableColumn(_) => Err(UiError::InvalidProps),
            Element::Pages(pages) => {
                let state = (&mut style, &mut slots);
                self.pages(world, parent, old, state, pages, path)
            }
            // A page goes in `Pages`, which mounts it as a column.
            Element::Page(_) => Err(UiError::InvalidProps),
            Element::Progress(p) => {
                ProgressBar::mount(world, parent, id, &p.label, p.value).map(|h| h.root)
            }
            Element::Spinner(p) => {
                UiSpinner::mount(world, parent, id, &p.label, p.size).map(|h| h.root)
            }
            Element::ProgressRing(p) => {
                rndr_ui::ProgressRing::mount(world, parent, id, &p.label, p.value, p.size)
                    .map(|h| h.root)
            }
            Element::Skeleton(s) => {
                rndr_ui::Skeleton::mount(world, parent, id, s.width, s.height).map(|h| h.root)
            }
            Element::RollingNumber(n) => {
                rndr_ui::RollingNumber::mount(world, parent, id, &n.text, n.role).map(|h| h.root)
            }
            Element::FlipCard(card) => {
                let state = (&mut style, &mut slots);
                self.flip_card(world, parent, old, state, card, path)
            }
            Element::SplitFlap(flap) => self.split_flap(world, parent, old, flap),
            Element::TextArea(area) => {
                let note = Note::under(Some(area.label.clone()), area.error.clone(), &area.help);
                self.noted(world, parent, old, note, |tree, world, wrapper, _| {
                    tree.text_area(world, wrapper, id, area)
                })
            }
            Element::Tabs(tabs) => self.tabs(world, parent, id, &mut slots, tabs, path),
            // A tab means something only among tabs.
            Element::Tab(_) => Err(UiError::InvalidProps),
            Element::Accordion(acc) => self.accordion(world, parent, id, &mut slots, acc, path),
            // A section means something only in an accordion.
            Element::AccordionSection(_) => Err(UiError::InvalidProps),
            Element::Composer(composer) => self.composer(world, parent, id, composer, path),
            Element::Dialog(dialog) => self.dialog(world, parent, old, &mut slots, dialog, path),
            Element::Card(card) => self.card(world, parent, id, &mut slots, card, path),
            Element::Callout(note) => self.callout(world, parent, id, &mut slots, note, path),
            Element::Sheet(sheet) => self.sheet(world, parent, old, &mut slots, sheet, path),
            Element::Toolbar(bar) => self.toolbar(world, parent, old, &mut slots, bar, path),
            Element::IconButton(button) => self.icon_button(world, parent, id, button, path),
            Element::Toast(toast) => self.toast(world, parent, id, toast, path),
            Element::Menu(menu) => self.menu(world, parent, id, menu, path),
            Element::ContextMenu(menu) => self.context_menu(world, parent, old, menu, path),
            Element::Shortcut(shortcut) => {
                let entity = old.unwrap_or_else(|| point(world, parent));
                if let Some(action) = shortcut.on_press.filter(|_| shortcut.enabled) {
                    self.routes.insert(entity, Route::Press(action));
                    self.want_keys(path, &shortcut.keys, entity, None);
                }
                Ok(entity)
            }
            Element::SettingsSection(section) => {
                self.settings_section(world, parent, id, &mut slots, section, path)
            }
            Element::SettingsRow(row) => {
                self.settings_row(world, parent, id, &mut slots, row, path)
            }
            Element::NavigationRow(row) => self.navigation_row(world, parent, id, row),
            Element::ShortcutRecorder(rec) => self.shortcut_recorder(world, parent, id, rec),
            // A menu item means something only in a menu.
            Element::MenuItem(_) => Err(UiError::InvalidProps),
            Element::Sidebar(bar) => self.sidebar(world, parent, id, bar, path),
            Element::Tree(tree) => self.tree_view(world, parent, id, tree, path),
            // Nodes mean something only in a tree.
            Element::TreeBranch(_) | Element::TreeItem(_) => Err(UiError::InvalidProps),
            // Rows and sections mean something only in a sidebar.
            Element::SidebarSection(_) | Element::SidebarItem(_) => Err(UiError::InvalidProps),
            Element::Split(split) => self.split(world, parent, id, &mut slots, split, path),
            Element::MenuBar(bar) => {
                let state = (&mut style, &mut slots);
                self.menu_bar(world, parent, old, state, bar, path)
            }
            Element::Palette(palette) => self.palette(world, parent, old, id, palette, path),
        };
        let (entity, target) = match mounted {
            Ok(entity) => (entity, self.targets.remove(&entity).unwrap_or(entity)),
            Err(error) => {
                self.problems.push(Problem {
                    path: path.clone(),
                    error,
                });
                // A widget that was on screen stays as it was.
                let entity = old?;
                let target = self.targets.remove(&entity).unwrap_or(entity);
                self.paths.insert(path.clone(), target);
                return Some(Node {
                    entity,
                    kind,
                    id,
                    style,
                    slots,
                });
            }
        };
        if old.is_none() {
            if row {
                world.insert(entity, LayoutMotion(GLIDE));
            }
            if self.mounted_once && !is_instant(world, entity) {
                motion::enter(world, entity, ENTER);
            }
        }
        self.paths.insert(path.clone(), target);
        Some(Node {
            entity,
            kind,
            id,
            style,
            slots,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn stack(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        kind: Kind,
        (style, slots): (&mut Style, &mut Vec<(&'static str, Slot)>),
        stack: Stack<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let axis = match kind {
            Kind::Row => Layout::row(),
            _ => Layout::column(),
        };
        let layout = Layout {
            gap: stack.gap,
            padding: stack.style.padding.unwrap_or(stack.padding),
            width: stack.width,
            height: stack.height,
            ..axis
        };
        let align = rndr_core::Align {
            justify: stack.justify,
            items: stack.align,
        };
        let entity = match old {
            Some(entity) => {
                world.insert(entity, layout);
                world.insert(entity, align);
                entity
            }
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let entity = world.spawn((layout, align));
                if kind == Kind::Scroll {
                    world.insert(entity, rndr_core::Scroll::default());
                }
                set_parent(world, entity, parent);
                entity
            }
        };
        apply_style(world, entity, style, &stack.style, None);
        *style = stack.style;
        if stack.instant {
            world.insert(entity, Instant);
        } else {
            world.remove::<Instant>(entity);
        }

        let mut old: HashMap<&'static str, Slot> = std::mem::take(slots).into_iter().collect();
        let mut order = Vec::new();
        let base = path.len();
        for slot in stack.slots {
            path.truncate(base);
            if base > 0 {
                path.push('/');
            }
            path.push_str(slot.name);
            let previous = old.remove(slot.name);
            let next = match (slot.content, previous) {
                (Content::One(view), previous) => {
                    let previous = match previous {
                        Some(Slot::One(n)) => Some(n),
                        Some(rows) => {
                            retire_slot(world, rows);
                            None
                        }
                        None => None,
                    };
                    self.node(world, entity, previous, *view, path, false)
                        .map(Slot::One)
                }
                (Content::Rows(rows), previous) => {
                    let mut previous: HashMap<Key, Node> = match previous {
                        Some(Slot::Rows(rows)) => rows.into_iter().collect(),
                        Some(one) => {
                            retire_slot(world, one);
                            HashMap::new()
                        }
                        None => HashMap::new(),
                    };
                    let list_path = path.len();
                    let mut seen = HashSet::new();
                    let mut next = Vec::new();
                    for (key, view) in rows.list {
                        if !seen.insert(key.clone()) {
                            // A repeated key would share one entity between two rows.
                            self.problems.push(Problem {
                                path: format!("{path}/{key}"),
                                error: UiError::IdentityConflict,
                            });
                            continue;
                        }
                        path.truncate(list_path);
                        path.push('/');
                        path.push_str(&key.to_string());
                        let old_row = previous.remove(&key);
                        if let Some(row) = self.node(world, entity, old_row, view, path, true) {
                            next.push((key, row));
                        }
                    }
                    path.truncate(list_path);
                    for (_, gone) in previous {
                        retire(world, gone);
                    }
                    Some(Slot::Rows(next))
                }
            };
            if let Some(next) = next {
                match &next {
                    Slot::One(n) => order.push(n.entity),
                    Slot::Rows(rows) => order.extend(rows.iter().map(|(_, n)| n.entity)),
                }
                slots.push((slot.name, next));
            }
        }
        path.truncate(base);
        for (_, gone) in old {
            retire_slot(world, gone);
        }
        place(world, entity, &order);
        if kind == Kind::Row {
            give_room_to_spacers(world, slots);
        }
        Ok(entity)
    }

    fn text(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        style: &mut Style,
        text: Text,
    ) -> Result<Entity, UiError> {
        let role = text.role.unwrap_or(Typography::Reading);
        let entity = match old {
            Some(entity) => {
                let label = world.get_mut::<Label>(entity).ok_or(UiError::Stale)?;
                if label.text != text.content {
                    label.text = text.content;
                }
                world.insert(entity, text_recipe(role));
                entity
            }
            None => rndr_ui::text(world, parent, &text.content, role)?,
        };
        apply_style(world, entity, style, &text.style, Some(role));
        *style = text.style;
        Ok(entity)
    }

    fn button(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        button: Button<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let shown = match button.icon {
            Some(icon) => format!("{} {}", icon.scalar(), button.label),
            None => button.label.clone(),
        };
        let mut props = ButtonProps::new(shown, HostIntent::Command(id.0));
        props.name = Some(button.label);
        props.variant = button.variant;
        props.enabled = button.enabled && button.on_press.is_some();
        let entity = UiButton::mount(world, parent, id, props)?.root;
        hug(world, entity);
        if let Some(action) = button.on_press.filter(|_| button.enabled) {
            self.routes.insert(entity, Route::Press(action));
            if let Some(keys) = &button.keys {
                self.want_keys(path, keys, entity, None);
            }
        }
        self.tip(world, entity, button.tooltip.as_deref())?;
        Ok(entity)
    }

    /// Describe `target` with `text`. A tooltip not asked for again goes at
    /// the end of [`Tree::sync`].
    fn tip(
        &mut self,
        world: &mut World,
        target: Entity,
        text: Option<&str>,
    ) -> Result<(), UiError> {
        if let Some(text) = text {
            let tip = UiTooltip::attach(world, target, text)?;
            self.tips.insert(target, tip);
        }
        Ok(())
    }

    /// A menu on `parent`, which answers the secondary gesture. The node
    /// itself is an empty point out of the parent's flow.
    fn context_menu(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        menu: ContextMenu<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let mut picks = HashMap::new();
        let mut keys = Vec::new();
        let platform = rndr_core::platform_of(world);
        let entries = menu_entries(&menu.slots, "", platform, &mut picks, &mut keys)?;
        // Every row would want the same keys; a Shortcut binds them once.
        for (at, _, _) in keys {
            self.problems.push(Problem {
                path: join(path, &at),
                error: UiError::InvalidProps,
            });
        }
        if entries.is_empty() || !world.is_alive(parent) {
            return Err(UiError::InvalidProps);
        }
        let entity = old.unwrap_or_else(|| point(world, parent));
        if menu.enabled {
            world.insert(parent, ContextTarget);
            let entries = entries.into();
            self.routes.insert(parent, Route::Menu { entries, picks });
        } else {
            // So the one around it answers.
            world.remove::<ContextTarget>(parent);
        }
        Ok(entity)
    }

    /// rndr_ui's toast over the foot of `parent`. Its buttons are at
    /// `{path}/undo` and `{path}/dismiss`.
    fn toast(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        toast: Toast<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        if !(toast.seconds >= 0.0 && toast.seconds.is_finite()) {
            return Err(UiError::InvalidProps);
        }
        let seconds = std::time::Duration::from_secs_f32(toast.seconds);
        let mut props = ToastProps::timed(toast.message, seconds);
        props.undo = toast.undo.clone();
        let root = UiToast::mount(world, parent, id, props)?.root;
        let inset = Space::X16.points();
        world.insert(
            root,
            rndr_core::Absolute {
                left: Some(inset),
                right: Some(inset),
                bottom: Some(inset),
                top: None,
            },
        );
        // Over what comes before it in the container.
        world.insert(root, rndr_core::Layer(10));
        let label = |e: &Entity| world.get::<Label>(*e).map(|l| l.text.clone());
        for button in children_of(world, root) {
            let name = match label(&button) {
                Some(text) if Some(&text) == toast.undo.as_ref() => "undo",
                Some(text) if text == "Dismiss" => "dismiss",
                _ => continue,
            };
            if world.has::<Focusable>(button) {
                self.paths.insert(join(path, name), button);
            }
        }
        self.routes.insert(
            root,
            Route::Toast {
                undo: toast.on_undo,
                close: toast.on_close,
            },
        );
        Ok(root)
    }

    /// A button that opens a menu built from `menu`'s entries.
    fn menu(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        menu: Menu<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let mut picks = HashMap::new();
        let mut keys = Vec::new();
        let platform = rndr_core::platform_of(world);
        // Ids come from paths inside the menu, so a menu in a list row gets
        // the same ones wherever the row is.
        let entries = menu_entries(&menu.slots, "", platform, &mut picks, &mut keys)?;
        if menu.label.trim().is_empty() || entries.is_empty() {
            return Err(UiError::InvalidProps);
        }
        // A chevron says it opens a menu; it is drawn, not announced.
        let shown = format!("{}  {}", menu.label, rndr_core::Icon::ChevronDown.scalar());
        let mut props = ButtonProps::new(shown, HostIntent::Command(id.0));
        props.name = Some(menu.label);
        props.enabled = menu.enabled;
        if menu.quiet {
            props.variant = rndr_ui::controls::ButtonVariant::Quiet;
        }
        let entity = UiButton::mount(world, parent, id, props)?.root;
        hug(world, entity);
        if menu.enabled {
            for (at, keys, id) in keys {
                // Only what can be picked; the rest leaves its keys alone.
                if picks.contains_key(&id) {
                    self.want_keys(&join(path, &at), &keys, entity, Some(id));
                }
            }
            let entries = entries.into();
            self.routes.insert(entity, Route::Menu { entries, picks });
        }
        self.tip(world, entity, menu.tooltip.as_deref())?;
        Ok(entity)
    }

    fn field(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        field: TextField<A>,
    ) -> Result<Entity, UiError> {
        if field.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let entity = if let Some(entity) = old {
            if let Some(value) = &field.value {
                let typed = world.get::<Label>(entity).ok_or(UiError::Stale)?;
                if typed.text != *value {
                    replace_field_text(world, entity, value);
                }
            }
            entity
        } else {
            if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                return Err(UiError::Stale);
            }
            let entity = world.spawn((
                Layout {
                    min_height: 32.0,
                    ..Layout::column()
                },
                Label::new(field.value.clone().unwrap_or_default()),
                CoreField,
                Focusable,
                CapturesKeys,
                UiRecipe(UiStyle {
                    padding: Some(Space::X8),
                    corner: Some(Corner::Control),
                    typography: Some(Typography::Label),
                    foreground: Some(Token::Text.into()),
                    ..UiStyle::default()
                }),
            ));
            world.insert(entity, FieldChrome { focus: entity });
            set_parent(world, entity, parent);
            entity
        };
        if let Some(layout) = world.get_mut::<Layout>(entity) {
            layout.width = field.width;
            layout.min_width = match field.width {
                Size::Fill => 120.0,
                _ => 0.0,
            };
        }
        world.insert(
            entity,
            Semantics {
                name: Some(field.label),
                description: String::new(),
                readonly: false,
            },
        );
        if field.placeholder.is_empty() {
            world.remove::<Placeholder>(entity);
        } else {
            world.insert(entity, Placeholder::new(field.placeholder));
        }
        // In a form, Enter sends the form's submit unless the field has its own.
        let submit = match (field.on_submit, &mut self.form) {
            (Some(own), _) => Some(own),
            (None, Some(form)) => {
                form.triggers.push(entity);
                let action = form.submit.clone();
                Some(Rc::new(move |_: String| action.clone()) as Send<String, A>)
            }
            (None, None) => None,
        };
        if field.on_change.is_some() || submit.is_some() {
            let route = Route::Field {
                change: field.on_change,
                submit,
            };
            self.routes.insert(entity, route);
        }
        Ok(entity)
    }

    /// `mount` in a column with a note under it: the error, or else the
    /// help; alone while there is nothing to show around it. In a form,
    /// `label`, for a control that shows none of its own, goes above it. A
    /// control that shows its own note (`own`) gets none from the kit. Along
    /// a row the column hugs a control that hugs, so it takes no more room
    /// than before. The column is the node; its path names what `mount`
    /// made. The note is also the description assistive tech reads, and an
    /// error marks the control [`rndr_core::Invalid`].
    fn noted(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        note: Note,
        mount: impl FnOnce(&mut Self, &mut World, Entity, Option<Entity>) -> Result<Entity, UiError>,
    ) -> Result<Entity, UiError> {
        let Note {
            label,
            error,
            help,
            own,
        } = note;
        let label = label.filter(|_| self.form.is_some());
        let invalid = error.is_some();
        let said = error.unwrap_or(help);
        let shown = if own { String::new() } else { said.clone() };
        let parts = old.and_then(|e| world.get::<Noted>(e).copied());
        // With nothing to show around it the control stands alone: core
        // clips each node to its rect, so a column around it would cut off a
        // shadow or focus ring. It moves in and out of the column, rather than
        // being made again, so it keeps its state and focus.
        if label.is_none() && shown.is_empty() {
            let old_inner = match (old, parts) {
                (Some(wrapper), Some(parts)) => {
                    set_parent(world, parts.inner, parent);
                    for gone in [parts.heading, parts.note].into_iter().flatten() {
                        rndr_core::despawn(world, gone);
                    }
                    rndr_core::despawn(world, wrapper);
                    Some(parts.inner)
                }
                (bare, _) => bare,
            };
            let inner = mount(self, world, parent, old_inner)?;
            let target = self.targets.get(&inner).copied().unwrap_or(inner);
            self.mark(world, target, &said, invalid);
            return Ok(inner);
        }
        let (wrapper, old_inner) = match (old, parts) {
            (Some(wrapper), Some(parts)) => (wrapper, Some(parts.inner)),
            (bare, _) => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let wrapper = world.spawn((
                    Layout {
                        width: Size::Fill,
                        gap: Space::X4.points(),
                        ..Layout::column()
                    },
                    NoteWrapper,
                ));
                set_parent(world, wrapper, parent);
                let bare = bare.filter(|e| world.is_alive(*e));
                if let Some(control) = bare {
                    set_parent(world, control, wrapper);
                }
                (wrapper, bare)
            }
        };
        let inner = mount(self, world, wrapper, old_inner)?;
        // As narrow as a control that hugs its text along a row; otherwise
        // filling. A fixed width is not copied: some controls measure
        // themselves after mounting.
        let hugs = world
            .get::<Layout>(inner)
            .is_some_and(|l| l.width == Size::Hug);
        let width = if hugs && in_row(world, parent)? {
            Size::Hug
        } else {
            Size::Fill
        };
        if let Some(layout) = world.get_mut::<Layout>(wrapper) {
            if layout.width != width {
                layout.width = width;
            }
        }
        let target = self.targets.remove(&inner).unwrap_or(inner);
        self.targets.insert(wrapper, target);

        self.mark(world, target, &said, invalid);

        let old_heading = parts.and_then(|p| p.heading);
        let heading = caption(world, wrapper, old_heading, label, Typography::Label)?;
        let mut note = parts.and_then(|p| p.note).filter(|n| world.is_alive(*n));
        if shown.is_empty() {
            if let Some(gone) = note.take() {
                rndr_core::despawn(world, gone);
            }
        } else {
            let entity = match note {
                Some(entity) => {
                    if let Some(label) = world.get_mut::<Label>(entity) {
                        if label.text != shown {
                            label.text = shown;
                        }
                    }
                    entity
                }
                None => rndr_ui::text(world, wrapper, &shown, Typography::Caption)?,
            };
            let mut recipe = text_recipe(Typography::Caption);
            if invalid {
                recipe.0.foreground = Some(Token::DangerText.into());
            }
            world.insert(entity, recipe);
            note = Some(entity);
        }
        let order: Vec<Entity> = heading.into_iter().chain([inner]).chain(note).collect();
        place(world, wrapper, &order);
        world.insert(
            wrapper,
            Noted {
                heading,
                inner,
                note,
            },
        );
        Ok(wrapper)
    }

    /// Tell assistive tech what `target`'s note says, and mark it invalid
    /// while it has an error, for the form to focus.
    fn mark(&mut self, world: &mut World, target: Entity, said: &str, invalid: bool) {
        match world.get_mut::<Semantics>(target) {
            Some(semantics) => {
                if semantics.description != said {
                    semantics.description = said.to_string();
                }
            }
            None if !said.is_empty() => world.insert(
                target,
                Semantics {
                    name: None,
                    description: said.to_string(),
                    readonly: false,
                },
            ),
            None => {}
        }
        if invalid {
            world.insert(target, rndr_core::Invalid);
            if let Some(form) = &mut self.form {
                form.invalid.push(target);
            }
        } else {
            world.remove::<rndr_core::Invalid>(target);
        }
    }

    /// A column of the form's children and its submit button. While its
    /// children mount, Enter in their text fields sends `on_submit`.
    fn form(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        state: (&mut Style, &mut Vec<(&'static str, Slot)>),
        form: crate::element::Form<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let has_button = form.has_button();
        let crate::element::Form {
            mut stack,
            submit,
            on_submit,
        } = form;
        if let (true, Some(action)) = (has_button, &on_submit) {
            let button = Button::new(submit)
                .variant(rndr_ui::controls::ButtonVariant::Primary)
                .on_press(action.clone());
            stack.slots.push(TreeSlot {
                name: "submit",
                content: Content::One(Box::new(crate::tree::IntoView::into_view(button))),
            });
        }
        let scope = on_submit.map(|submit| FormScope {
            submit,
            triggers: Vec::new(),
            invalid: Vec::new(),
        });
        // A form inside another sends its own submit.
        let outer = std::mem::replace(&mut self.form, scope);
        let mounted = self.stack(world, parent, old, Kind::Form, state, stack, path);
        let scope = std::mem::replace(&mut self.form, outer);
        let entity = mounted?;
        if let Some(scope) = scope {
            let button = if path.is_empty() {
                "submit".to_string()
            } else {
                format!("{path}/submit")
            };
            let button = self.paths.get(&button).copied().filter(|_| has_button);
            for trigger in scope.triggers.into_iter().chain(button) {
                self.submits.insert(trigger, entity);
            }
            self.form_errors.insert(entity, scope.invalid);
        }
        Ok(entity)
    }

    fn checkbox(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        check: Checkbox<A>,
    ) -> Result<Entity, UiError> {
        let mut props = SelectionProps::new(check.label);
        props.enabled = check.enabled && check.on_change.is_some();
        props.description = check.note.said();
        let entity = UiCheckbox::mount(world, parent, id, props, check.checked)?.root;
        if let Some(send) = check.on_change.filter(|_| check.enabled) {
            self.routes.insert(entity, Route::Check(send));
        }
        Ok(entity)
    }

    /// A row with the label, then rndr_ui's switch, which has no text of its
    /// own. The row is the node; its path names the switch.
    fn switch(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        id: UiId,
        switch: Switch<A>,
    ) -> Result<Entity, UiError> {
        if switch.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let row = match old {
            Some(row) => {
                let label = children_of(world, row)
                    .into_iter()
                    .find(|child| world.has::<Label>(*child))
                    .ok_or(UiError::Stale)?;
                let text = world.get_mut::<Label>(label).ok_or(UiError::Stale)?;
                if text.text != switch.label {
                    text.text.clone_from(&switch.label);
                }
                row
            }
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let row = world.spawn((
                    // The label fills what the switch leaves. In a row that
                    // hugs, that is no width, and the label wraps a letter a line.
                    Layout {
                        gap: Space::X8.points(),
                        width: Size::Fill,
                        ..Layout::row()
                    },
                    rndr_core::Align {
                        justify: rndr_core::Justify::Start,
                        items: rndr_core::Items::Center,
                    },
                ));
                set_parent(world, row, parent);
                let label = rndr_ui::text(world, row, &switch.label, Typography::Label)?;
                if let Some(layout) = world.get_mut::<Layout>(label) {
                    layout.width = Size::Fill;
                }
                row
            }
        };
        let enabled = switch.enabled && switch.on_change.is_some();
        let target = UiSwitch::mount(world, row, id, &switch.label, switch.checked, enabled)?.root;
        self.targets.insert(row, target);
        if let Some(send) = switch.on_change.filter(|_| switch.enabled) {
            self.routes.insert(target, Route::Check(send));
        }
        Ok(row)
    }

    fn slider(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slider: Slider<A>,
    ) -> Result<Entity, UiError> {
        let range = NumberRange {
            min: slider.min,
            max: slider.max,
            step: slider.step,
            page: slider.step * 10.0,
        };
        let enabled = slider.enabled && slider.on_change.is_some();
        let entity = if slider.stepper {
            let mut props = NumberProps::new(slider.label);
            props.enabled = enabled;
            props.description = slider.note.said();
            props.range = range;
            let handle = UiNumber::mount(world, parent, id, props, slider.value)?;
            // Typing and set-value go to the spin button inside.
            self.targets.insert(handle.root, handle.field);
            // Framed like a text field: the row of −, the number and +.
            if let Some(row) = world
                .get::<rndr_core::Parent>(handle.field)
                .map(|p| p.entity)
            {
                if !world.has::<FieldChrome>(row) {
                    world.insert(
                        row,
                        FieldChrome {
                            focus: handle.field,
                        },
                    );
                    world.insert(
                        row,
                        UiRecipe(UiStyle {
                            corner: Some(Corner::Control),
                            ..UiStyle::default()
                        }),
                    );
                }
            }
            handle.root
        } else {
            let mut props = SliderProps::new(slider.label);
            props.enabled = enabled;
            props.description = slider.note.said();
            props.range = range;
            let handle = UiSlider::mount(world, parent, id, props, slider.value)?;
            slider_looks(world, handle, slider.show_label);
            world.insert(handle.root, rndr_core::OwnsDrag);
            handle.root
        };
        if let Some(send) = slider.on_change.filter(|_| slider.enabled) {
            let release = slider.on_release;
            self.routes.insert(
                entity,
                Route::Slide {
                    change: send,
                    release,
                },
            );
        }
        Ok(entity)
    }

    fn select(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        choice: Choice<A>,
    ) -> Result<Entity, UiError> {
        let mut props = SelectionProps::new(choice.label);
        props.enabled = choice.enabled && choice.on_change.is_some();
        props.description = choice.note.said();
        let options: Vec<SelectOption> = (0..)
            .zip(choice.labels)
            .map(|(index, label)| SelectOption::new(index, label))
            .collect();
        let selected = choice.selected.map(|index| OptionId(index as u64));
        let entity = match choice.look {
            Look::Popup => {
                let entity =
                    SingleSelect::mount(world, parent, id, props, &options, selected)?.root;
                // Full width down a column, like a field. Along a row it would
                // share the width with its siblings and cut its own text short.
                if in_row(world, parent)? {
                    hug(world, entity);
                }
                entity
            }
            Look::Radio => RadioGroup::mount(world, parent, id, props, &options, selected)?.root,
            Look::Segmented => {
                SegmentedControl::mount(world, parent, id, props, &options, selected)?.root
            }
        };
        if let Some(send) = choice.on_change.filter(|_| choice.enabled) {
            self.routes.insert(entity, Route::Choose(send));
        }
        Ok(entity)
    }
}

/// Core shares a row's leftover width evenly among the children that fill
/// it, and text, check boxes and switches fill by default. A filling spacer
/// is meant to take all of it, so while a row has one those are only as wide
/// as they read.
fn give_room_to_spacers(world: &mut World, slots: &[(&'static str, Slot)]) {
    let mut all: Vec<&Node> = Vec::new();
    for (_, slot) in slots {
        match slot {
            Slot::One(node) => all.push(node),
            Slot::Rows(rows) => all.extend(rows.iter().map(|(_, n)| n)),
        }
    }
    let spacer = all.iter().any(|n| {
        n.kind == Kind::Spacer
            && world
                .get::<Layout>(n.entity)
                .is_some_and(|l| l.width == Size::Fill)
    });
    let readable = |kind| matches!(kind, Kind::Text | Kind::Checkbox | Kind::Switch);
    for node in all.iter().filter(|n| readable(n.kind)) {
        // A noted control is hugged along with its note.
        let inner = world.get::<Noted>(node.entity).map(|n| n.inner);
        let parts = [Some(node.entity), inner];
        if spacer {
            parts.into_iter().flatten().for_each(|e| hug_text(world, e));
            world.insert(node.entity, Hugged);
        } else if world.remove::<Hugged>(node.entity).is_some() {
            for entity in parts.into_iter().flatten() {
                if let Some(layout) = world.get_mut::<Layout>(entity) {
                    layout.width = Size::Fill;
                }
            }
        }
    }
}

/// Size `entity` and the text in it to what they read, leaving any other
/// parts, such as a check box's box, as their widget drew them.
fn hug_text(world: &mut World, entity: Entity) {
    if let Some(layout) = world.get_mut::<Layout>(entity) {
        layout.width = Size::Hug;
    }
    let mut stack = children_of(world, entity);
    while let Some(child) = stack.pop() {
        if world.has::<Label>(child)
            && !world.get::<Label>(child).is_some_and(|l| l.text.is_empty())
        {
            if let Some(layout) = world.get_mut::<Layout>(child) {
                layout.width = Size::Hug;
            }
            if let Some(label) = world.get_mut::<Label>(child) {
                label.overflow = TextOverflow::Visible;
            }
        }
        stack.extend(children_of(world, child));
    }
}

/// Hugged for a spacer, and to fill again when the spacer goes.
#[derive(Clone, Copy)]
struct Hugged;
impl rndr_core::Component for Hugged {}

impl<A: Clone + 'static> Tree<A> {
    /// rndr_ui's virtual list, told which rows exist. It realizes the ones in
    /// view during layout, through [`crate::list::compose`].
    fn list(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        list: crate::element::List<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        use crate::list::{item_id, items, ListRoute, ListState, Lists};
        use rndr_ui::collections::{ListView, ViewProps};

        let [slot] = <[_; 1]>::try_from(list.slots).map_err(|_| UiError::InvalidProps)?;
        let Content::Rows(rows) = slot.content else {
            return Err(UiError::InvalidProps);
        };
        let rows_path = join(path, slot.name);
        let mut described = Vec::new();
        let mut by_id = HashMap::new();
        for (key, view) in rows.list {
            let id = item_id(&key);
            if by_id.contains_key(&id) {
                self.problems.push(Problem {
                    path: format!("{rows_path}/{key}"),
                    error: UiError::IdentityConflict,
                });
                continue;
            }
            described.push((key.clone(), id, crate::element::spoken(&view)));
            by_id.insert(id, (key, view));
        }

        // A list already on screen keeps its realized rows; a new one waits
        // for rndr_ui to hand back its root.
        let mut lists = world
            .local_mut::<Lists<A>>()
            .map(std::mem::take)
            .unwrap_or_default();
        lists.states.retain(|root, _| world.is_alive(*root));
        lists.generation += 1;
        let mut state = ListState::new(rows_path, by_id, lists.generation);
        let known = lists
            .states
            .keys()
            .find(|root| {
                world.get::<rndr_core::Parent>(**root).map(|p| p.entity) == Some(parent)
                    && world.get::<UiKeyOf>(**root).is_some_and(|k| k.0 == id)
            })
            .copied();
        match known {
            Some(root) => {
                let old = lists.states.remove(&root).expect("found above");
                state.realized = old.realized;
                lists.states.insert(root, state);
            }
            None => lists.pending = Some((parent, state)),
        }
        world.insert_local(lists);

        let mut props = ViewProps::new(list.label);
        props.empty = list.empty;
        if list.on_move.is_some() {
            props = props.with_reorder();
        }
        let mounted = ListView::mount_virtual(
            world,
            parent,
            id,
            props,
            &items(&described),
            list.row_height,
            crate::list::compose::<A>,
        );
        // A list that realized no row yet is still waiting for its root.
        let pending = world
            .local_mut::<Lists<A>>()
            .and_then(|lists| lists.pending.take());
        let handle = mounted?;
        let root = handle.root;
        if let Some((_, state)) = pending {
            if let Some(lists) = world.local_mut::<Lists<A>>() {
                lists.states.insert(root, state);
            }
        }
        world.insert(root, UiKeyOf(id));
        if let Some(layout) = world.get_mut::<Layout>(root) {
            layout.width = list.width;
            layout.height = list.height;
        }
        let selected = list
            .selected
            .as_ref()
            .map(item_id)
            .filter(|id| described.iter().any(|(_, known, _)| known == id));
        if handle.selected(world) != selected {
            handle.select(world, selected)?;
        }
        if list.on_select.is_some() || list.on_activate.is_some() || list.on_move.is_some() {
            let order = Rc::new(described.iter().map(|(_, id, _)| *id).collect());
            let route = ListRoute {
                select: list.on_select,
                activate: list.on_activate,
                selected,
                keys: None,
                moved: list.on_move.map(|send| (order, send)),
            };
            self.routes.insert(root, Route::List(route));
        }
        Ok(root)
    }
}

impl<A: Clone + 'static> Tree<A> {
    /// rndr_ui's data table. Each cell is mounted by its own small tree,
    /// as a list row is; their paths are `{rows}/{key}/{column}/..` and
    /// their routes join the screen's. A column's header is at its name.
    fn table(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        table: crate::element::Table<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        use rndr_core::Items;
        use rndr_ui::data::{CellAlignment, DataTable, SortDirection, SortState, TableProps};

        let join = |name: &str| {
            if path.is_empty() {
                name.to_string()
            } else {
                format!("{path}/{name}")
            }
        };
        let mut columns = Vec::new();
        let mut names = Vec::new();
        for (name, column) in table.columns() {
            names.push((column_id(name), name));
            columns.push(rndr_ui::data::Column {
                id: column_id(name),
                label: column.label.clone(),
                width: column.width,
                alignment: match column.align {
                    Items::Center => CellAlignment::Center,
                    Items::End => CellAlignment::End,
                    Items::Start | Items::Stretch => CellAlignment::Start,
                },
                sortable: column.sortable && table.on_sort.is_some(),
            });
        }
        let sort = match table.sort {
            Some(sort) => {
                let Some((id, _)) = names.iter().find(|(_, n)| *n == sort.column) else {
                    return Err(UiError::InvalidProps);
                };
                Some(SortState {
                    column: *id,
                    direction: if sort.ascending {
                        SortDirection::Ascending
                    } else {
                        SortDirection::Descending
                    },
                })
            }
            None => None,
        };
        let rows_slot = table.slots.iter().find_map(|slot| match &slot.content {
            Content::Rows(rows) => Some((slot.name, rows.clone())),
            Content::One(_) => None,
        });
        let slots_ok = table.slots.iter().all(|slot| match &slot.content {
            Content::Rows(_) => true,
            Content::One(view) => matches!(view.element, Element::TableColumn(_)),
        });
        let rows_count = table
            .slots
            .iter()
            .filter(|s| matches!(s.content, Content::Rows(_)))
            .count();
        if !slots_ok || rows_count > 1 || columns.is_empty() {
            return Err(UiError::InvalidProps);
        }
        let (rows_name, rows) =
            rows_slot.unwrap_or(("rows", crate::tree::Rows { list: Vec::new() }));
        let rows_path = join(rows_name);

        // Each row's cells, by column name; a name that is no column is a problem.
        let mut by_id: HashMap<ItemId, (Key, HashMap<&'static str, View<A>>)> = HashMap::new();
        let mut items = Vec::new();
        for (key, view) in rows.list {
            let id = crate::list::item_id(&key);
            if by_id.contains_key(&id) {
                self.problems.push(Problem {
                    path: format!("{rows_path}/{key}"),
                    error: UiError::IdentityConflict,
                });
                continue;
            }
            let spoken = crate::element::spoken(&view);
            let Element::Row(row) = view.element else {
                self.problems.push(Problem {
                    path: format!("{rows_path}/{key}"),
                    error: UiError::InvalidProps,
                });
                continue;
            };
            let mut cells = HashMap::new();
            for slot in row.slots {
                match slot.content {
                    Content::One(cell) if names.iter().any(|(_, n)| *n == slot.name) => {
                        cells.insert(slot.name, *cell);
                    }
                    _ => self.problems.push(Problem {
                        path: format!("{rows_path}/{key}/{}", slot.name),
                        error: UiError::InvalidProps,
                    }),
                }
            }
            items.push(Item {
                id,
                name: if spoken.is_empty() {
                    key.to_string()
                } else {
                    spoken
                },
                enabled: true,
            });
            by_id.insert(id, (key, cells));
        }

        let mut props = TableProps::new(table.label);
        props.empty = table.empty;
        props.body_height = table.height;
        props.sort = sort;
        props.enabled = true;
        let mut cells = self.carried_tables.remove(&id.0).unwrap_or_default();
        let mut seen = HashSet::new();
        let handle = DataTable::mount(
            world,
            parent,
            id,
            props,
            &columns,
            &items,
            |world, slot, item, column| {
                let Some((_, row)) = by_id.get(&item.id) else {
                    return;
                };
                seen.insert((item.id, column.id.0));
                let tree = cells
                    .trees
                    .entry((item.id, column.id.0))
                    .or_insert_with(Tree::row);
                match names
                    .iter()
                    .find(|(id, _)| *id == column.id)
                    .and_then(|(_, n)| row.get(n))
                {
                    Some(view) => tree.sync(world, slot.content, view.clone()),
                    None => tree.clear(world),
                }
            },
        )?;
        // Cells of rows and columns that went went with them.
        cells.trees.retain(|cell, _| seen.contains(cell));

        // The cells' paths, routes and problems are the screen's.
        for ((item, column), tree) in &cells.trees {
            let (Some((key, _)), Some((_, name))) = (
                by_id.get(item),
                names.iter().find(|(id, _)| id.0 == *column),
            ) else {
                continue;
            };
            let base = format!("{rows_path}/{key}/{name}");
            for at in tree.paths() {
                let Some(entity) = tree.entity(at) else {
                    continue;
                };
                let full = if at.is_empty() {
                    base.clone()
                } else {
                    format!("{base}/{at}")
                };
                self.paths.insert(full, entity);
            }
            self.routes
                .extend(tree.routes.iter().map(|(e, r)| (*e, r.clone())));
            for problem in &tree.problems {
                let path = if problem.path.is_empty() {
                    base.clone()
                } else {
                    format!("{base}/{}", problem.path)
                };
                self.problems.push(Problem {
                    path,
                    error: problem.error,
                });
            }
            // A row is at its key: the row a cell sits in.
            if let Some(cell) = handle.cell(world, *item, ColumnId(*column)) {
                if let Some(row) = row_of(world, cell.root) {
                    self.paths.insert(format!("{rows_path}/{key}"), row);
                }
            }
        }
        for (id, name) in &names {
            if let Some(header) = handle.header(world, *id) {
                self.paths.insert(join(name), header);
            }
        }
        self.tables.insert(id.0, cells);

        let keys: HashMap<ItemId, Key> = by_id
            .iter()
            .map(|(id, (key, _))| (*id, key.clone()))
            .collect();
        let selected = table
            .selected
            .as_ref()
            .map(crate::list::item_id)
            .filter(|id| keys.contains_key(id));
        if handle.rows.selected(world) != selected {
            handle.rows.select(world, selected)?;
        }
        if table.on_select.is_some() || table.on_activate.is_some() {
            let route = crate::list::ListRoute {
                select: table.on_select,
                activate: table.on_activate,
                selected,
                keys: Some(Rc::new(keys)),
                moved: None,
            };
            self.routes.insert(handle.rows.root, Route::List(route));
        }
        if let Some(send) = table.on_sort {
            self.routes.insert(
                handle.root,
                Route::Sort {
                    send,
                    columns: names,
                },
            );
        }
        Ok(handle.root)
    }

    /// rndr_ui's text area. Its path names the field inside, which is what
    /// takes focus and text.
    fn text_area(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        area: crate::element::TextArea<A>,
    ) -> Result<Entity, UiError> {
        let props = TextAreaProps::new(area.label)
            .placeholder(area.placeholder)
            .lines(area.min_lines, area.max_lines);
        let handle = UiTextArea::mount(world, parent, id, props)?;
        if let Some(value) = &area.value {
            if handle.text(world)? != *value {
                handle.set_text(world, value)?;
            }
        }
        self.targets.insert(handle.root, handle.field);
        if let Some(send) = area.on_change {
            let route = Route::Field {
                change: Some(send),
                submit: None,
            };
            self.routes.insert(handle.field, route);
        }
        Ok(handle.root)
    }

    /// rndr_ui's tab strip, with each tab's body in its panel. A tab's
    /// path names its header, which a press selects; its children are
    /// under it.
    fn tabs(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slots: &mut Vec<(&'static str, Slot)>,
        tabs: crate::element::TabsNode<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        if !tabs.valid {
            return Err(UiError::InvalidProps);
        }
        let mut specs = Vec::new();
        let mut bodies = Vec::new();
        for slot in tabs.slots {
            let (Content::One(view), name) = (slot.content, slot.name) else {
                return Err(UiError::InvalidProps);
            };
            let Element::Tab(body) = view.element else {
                return Err(UiError::InvalidProps);
            };
            let mut hash = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(name, &mut hash);
            let tab = std::hash::Hasher::finish(&hash);
            specs.push(TabSpec::new(tab, body.label).closable(false));
            bodies.push((name, body.stack));
        }
        let ids: Vec<TabId> = specs.iter().map(|spec| spec.id).collect();
        let shown = tabs.selected.unwrap_or(0);
        let mut props = TabStripProps::new(tabs.label);
        props.enabled = tabs.enabled && tabs.on_select.is_some();
        let handle = TabStrip::mount(world, parent, id, props, &specs, ids[shown])?;

        let mut old: HashMap<&'static str, Slot> = std::mem::take(slots).into_iter().collect();
        let base = path.len();
        for ((name, stack), tab) in bodies.into_iter().zip(&ids) {
            let panel = handle.panel(world, *tab).ok_or(UiError::Stale)?;
            path.truncate(base);
            if base > 0 {
                path.push('/');
            }
            path.push_str(name);
            let previous = match old.remove(name) {
                Some(Slot::One(node)) => Some(node),
                Some(rows) => {
                    retire_slot(world, rows);
                    None
                }
                None => None,
            };
            let body = View::new(Element::Column(stack));
            if let Some(node) = self.node(world, panel, previous, body, path, false) {
                slots.push((name, Slot::One(node)));
            }
            if let Some(header) = handle.tab(world, *tab) {
                self.paths.insert(path.clone(), header);
            }
        }
        path.truncate(base);
        // A removed tab's panel went with it.
        for (_, gone) in old {
            retire_slot(world, gone);
        }
        if let Some(send) = tabs.on_select.filter(|_| tabs.enabled) {
            let route = Route::Tabs { send, ids, shown };
            self.routes.insert(handle.root, route);
        }
        Ok(handle.root)
    }
}

impl<A: Clone + 'static> Tree<A> {
    /// A back stack: a column of the back button, the top page's title and
    /// the pages, of which only the last is shown. The others stay mounted
    /// under [`rndr_core::Hidden`], so going back finds them as they were.
    fn pages(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        (style, slots): (&mut Style, &mut Vec<(&'static str, Slot)>),
        pages: crate::element::Pages<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        if pages.pages().is_none() {
            return Err(UiError::InvalidProps);
        }
        let back = pages.back_to().zip(pages.on_back.clone());
        let transition = pages.transition;
        let crate::element::Pages {
            slots: mut given, ..
        } = pages;
        let Some(TreeSlot {
            name,
            content: Content::Rows(rows),
        }) = given.pop()
        else {
            return Err(UiError::InvalidProps);
        };
        let mut title = String::new();
        let mut list = Vec::new();
        for (key, view) in rows.list {
            let Element::Page(page) = view.element else {
                return Err(UiError::InvalidProps);
            };
            title = page.title;
            list.push((key, View::new(Element::Column(page.stack))));
        }

        // A popped page slides away over the one under it, lifted out of the
        // flow so that page takes its place at once. Pages popped from under
        // it go at once.
        let keep: HashSet<&Key> = list.iter().map(|(key, _)| key).collect();
        let mut popped = false;
        // So does the back button when there is nowhere left to go back to.
        if back.is_none() {
            if let Some(at) = slots.iter().position(|(slot, _)| *slot == "back") {
                if let (_, Slot::One(button)) = slots.remove(at) {
                    drop_now(world, button);
                }
            }
        }
        for (slot, held) in slots.iter_mut() {
            if let (true, Slot::Rows(rows)) = (*slot == name, held) {
                let top = rows.last().map(|(_, page)| page.entity);
                for (_, gone) in rows.extract_if(.., |(key, _)| !keep.contains(key)) {
                    self.covered.remove(&gone.entity);
                    if Some(gone.entity) == top {
                        popped = true;
                        slide_away(world, gone, transition);
                    } else {
                        drop_now(world, gone);
                    }
                }
            }
        }

        let mut stack = Stack {
            gap: Space::X8.points(),
            padding: 0.0, // design-lint: The pages bring their own padding.
            align: rndr_core::Items::default(),
            justify: rndr_core::Justify::default(),
            width: rndr_core::Size::Fill,
            height: rndr_core::Size::Fill,
            instant: false,
            style: Style::new(),
            slots: Vec::new(),
        };
        if let Some((label, action)) = &back {
            let button = Button::new(label.as_str()).on_press(action.clone());
            stack.slots.push(TreeSlot {
                name: "back",
                content: Content::One(Box::new(crate::tree::IntoView::into_view(button))),
            });
        }
        if !title.is_empty() {
            let heading = Text::new(title).role(Typography::Heading);
            stack.slots.push(TreeSlot {
                name: "title",
                content: Content::One(Box::new(crate::tree::IntoView::into_view(heading))),
            });
        }
        stack.slots.push(TreeSlot {
            name,
            content: Content::Rows(crate::tree::Rows { list }),
        });
        let before: HashSet<Entity> = slots
            .iter()
            .filter(|(slot, _)| *slot == name)
            .flat_map(|(_, held)| match held {
                Slot::Rows(rows) => rows.iter().map(|(_, page)| page.entity).collect(),
                Slot::One(page) => vec![page.entity],
            })
            .collect();
        let entity = self.stack(world, parent, old, Kind::Pages, (style, slots), stack, path)?;

        let Some((_, Slot::Rows(shown))) = slots.iter().find(|(slot, _)| *slot == name) else {
            return Ok(entity);
        };
        if let Some((_, top)) = shown.last() {
            if !before.contains(&top.entity) && !before.is_empty() {
                // Pushed: it comes in over the page it covers. A turning
                // page keeps inside the stack's room.
                if matches!(transition, PageTransition::Flip | PageTransition::Fold) {
                    world.insert(top.entity, flip::Fit);
                }
                motion::enter(world, top.entity, page_transition(transition).0);
            } else if popped {
                // Back: the page under comes back from just behind it.
                motion::enter(world, top.entity, page_transition(transition).2);
            }
        }
        let focus = world.resource::<rndr_core::Focus>().and_then(|f| f.entity);
        let last = shown.len().saturating_sub(1);
        // A covered page has no paths: it can't be pressed, typed into or
        // focused until it is on top again.
        let rows_at = if path.is_empty() {
            name.to_string()
        } else {
            format!("{path}/{name}")
        };
        for (key, _) in &shown[..last] {
            let page = format!("{rows_at}/{key}");
            let under = format!("{page}/");
            self.paths
                .retain(|at, _| at != &page && !at.starts_with(&under));
        }
        for (i, (_, page)) in shown.iter().enumerate() {
            let page = page.entity;
            if i < last && !world.has::<rndr_core::Hidden>(page) {
                world.insert(page, rndr_core::Hidden);
                if let Some(focus) = focus.filter(|f| is_within(world, *f, page)) {
                    self.covered.insert(page, focus);
                    rndr_core::release_focus(world);
                }
            } else if i == last && world.has::<rndr_core::Hidden>(page) {
                world.remove::<rndr_core::Hidden>(page);
                if let Some(focus) = self.covered.remove(&page) {
                    if world.is_alive(focus) {
                        rndr_core::request_focus(world, focus);
                    }
                }
            }
        }
        if back.is_some() && !self.row {
            let at = if path.is_empty() {
                "back".to_string()
            } else {
                format!("{path}/back")
            };
            if let Some(button) = self.paths.get(&at).copied() {
                self.want_keys(&at, crate::element::BACK_KEYS, button, None);
            }
        }
        Ok(entity)
    }

    /// rndr_ui's dialog, open while it is in the view. Its title heads a
    /// column of its children; the dialog's path names its frame, and its
    /// children are under it.
    fn dialog(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        slots: &mut Vec<(&'static str, Slot)>,
        dialog: crate::element::Dialog<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let title = dialog.title.trim().to_string();
        let handle = match old {
            Some(root) => {
                let handle = OverlayHandle { root };
                if let Some(semantics) = world.get_mut::<Semantics>(root) {
                    semantics.name = Some(title.clone());
                }
                handle
            }
            None => UiDialog::new(world, parent, &title)?,
        };
        let mut stack = dialog.stack;
        let heading = crate::element::Text::new(title).role(Typography::Title);
        let heading = Content::One(Box::new(crate::tree::IntoView::into_view(heading)));
        stack.slots.insert(
            0,
            crate::tree::Slot {
                name: "title",
                content: heading,
            },
        );
        let previous = match slots.pop() {
            Some((_, Slot::One(node))) => Some(node),
            _ => None,
        };
        // The column is the dialog's own body: it shares the dialog's path.
        let body = View::new(Element::Column(stack));
        if let Some(node) = self.node(world, handle.root, previous, body, path, false) {
            slots.push(("", Slot::One(node)));
        }
        // Never wider than the window it opens over.
        let room = world
            .resource::<rndr_core::Viewport>()
            .map_or(f32::INFINITY, |v| v.width - 2.0 * Space::X16.points());
        if let Some(layout) = world.get_mut::<Layout>(handle.root) {
            // rndr_ui's dialog width, or the room there is.
            layout.width = Size::Px(room.clamp(0.0, 440.0));
        }
        if !handle.is_open(world) {
            handle.open(world, None)?;
        }
        self.routes
            .insert(handle.root, Route::Dialog(dialog.on_close));
        Ok(handle.root)
    }
}

/// A text field drawn like rndr_ui's text area, so it reads as a field on
/// any surface: a faint fill and a hairline, and the focus colour while it
/// has focus.
#[derive(Clone, Copy)]
pub(crate) struct FieldChrome {
    /// Lit while this has focus: the field itself, or the one it frames.
    focus: Entity,
}
impl rndr_core::Component for FieldChrome {}

/// A control with a note under it, in the column that is its node.
/// Marks the column a note's control sits in, before its parts are known.
struct NoteWrapper;
impl rndr_core::Component for NoteWrapper {}

/// What [`Tree::noted`] shows around a control.
struct Note {
    /// Shown above it in a form.
    label: Option<String>,
    error: Option<String>,
    help: String,
    /// The control shows the note itself.
    own: bool,
}

impl Note {
    fn under(label: Option<String>, error: Option<String>, help: &str) -> Self {
        Self {
            label,
            error,
            help: help.to_string(),
            own: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Noted {
    heading: Option<Entity>,
    inner: Entity,
    note: Option<Entity>,
}
impl rndr_core::Component for Noted {}

/// A line of `text` in `parent`, kept in `old` when it is there; none, and
/// `old` gone, without text.
fn caption(
    world: &mut World,
    parent: Entity,
    old: Option<Entity>,
    text: Option<String>,
    role: Typography,
) -> Result<Option<Entity>, UiError> {
    let old = old.filter(|e| world.is_alive(*e));
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        if let Some(gone) = old {
            rndr_core::despawn(world, gone);
        }
        return Ok(None);
    };
    match old {
        Some(entity) => {
            if let Some(label) = world.get_mut::<Label>(entity) {
                if label.text != text {
                    label.text = text;
                }
            }
            Ok(Some(entity))
        }
        None => rndr_ui::text(world, parent, &text, role).map(Some),
    }
}

/// The cells of one table: a small tree for each, as a list row has.
struct Cells<A> {
    trees: HashMap<(ItemId, u64), Tree<A>>,
}
impl<A> Default for Cells<A> {
    fn default() -> Self {
        Self {
            trees: HashMap::new(),
        }
    }
}

/// A column's id in rndr_ui: its name's hash, never zero.
fn column_id(name: &str) -> ColumnId {
    let mut hash = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(name, &mut hash);
    ColumnId(std::hash::Hasher::finish(&hash).max(1))
}

/// A form while its children mount.
struct FormScope<A> {
    submit: A,
    /// Its text fields that send `submit` on Enter.
    triggers: Vec<Entity>,
    /// Its fields with errors, in view order.
    invalid: Vec<Entity>,
}

/// Bring each [`FieldChrome`] up to date with the theme and focus.
pub(crate) fn field_chrome(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let focus = world.resource::<rndr_core::Focus>().and_then(|f| f.entity);
    let fill = theme.color(Token::Text).with_alpha(0.05);
    for entity in world.entities_with::<FieldChrome>() {
        let Some(chrome) = world.get::<FieldChrome>(entity).copied() else {
            continue;
        };
        let focused = focus == Some(chrome.focus);
        let invalid = world.has::<rndr_core::Invalid>(chrome.focus);
        let border = rndr_core::Border {
            color: match (invalid, focused) {
                (true, _) => theme.color(Token::DangerStroke),
                (false, true) => theme.color(Token::Focus),
                (false, false) => theme.color(Token::Text).with_alpha(0.14),
            },
            width: if focused { 2.0 } else { 1.0 },
        };
        if world.get::<rndr_core::Color>(entity) != Some(&fill) {
            world.insert(entity, fill);
        }
        if world.get::<rndr_core::Border>(entity) != Some(&border) {
            world.insert(entity, border);
        }
    }
}

/// The id a list root was mounted under, so it is found again.
#[derive(Clone, Copy)]
struct UiKeyOf(UiId);
impl rndr_core::Component for UiKeyOf {}

/// Along `parent`'s axis: `true` for a row.
fn in_row(world: &World, parent: Entity) -> Result<bool, UiError> {
    if !world.is_alive(parent) {
        return Err(UiError::Stale);
    }
    // A control under a note lays out where its note does.
    if world.has::<NoteWrapper>(parent) {
        let outer = world
            .get::<rndr_core::Parent>(parent)
            .ok_or(UiError::Stale)?;
        return in_row(world, outer.entity);
    }
    let layout = world.get::<Layout>(parent).ok_or(UiError::Stale)?;
    Ok(layout.axis == rndr_core::Axis::Row)
}

/// One point across the parent's axis, the whole way along the other.
fn divider(world: &mut World, parent: Entity, old: Option<Entity>) -> Result<Entity, UiError> {
    let row = in_row(world, parent)?;
    let entity = match old {
        Some(entity) => entity,
        None => rndr_ui::separator(world, parent)?,
    };
    let layout = world.get_mut::<Layout>(entity).ok_or(UiError::Stale)?;
    (layout.width, layout.height) = match row {
        true => (Size::Px(1.0), Size::Fill),
        false => (Size::Fill, Size::Px(1.0)),
    };
    Ok(entity)
}

/// Nothing to draw; it only takes room along the parent's axis.
fn spacer(
    world: &mut World,
    parent: Entity,
    old: Option<Entity>,
    size: Option<f32>,
) -> Result<Entity, UiError> {
    let row = in_row(world, parent)?;
    let along = size.map_or(Size::Fill, Size::Px);
    let (width, height) = match row {
        true => (along, Size::Px(0.0)),
        false => (Size::Px(0.0), along),
    };
    let layout = Layout {
        width,
        height,
        ..Layout::column()
    };
    let entity = match old {
        Some(entity) => entity,
        None => {
            let entity = world.spawn((layout,));
            set_parent(world, entity, parent);
            entity
        }
    };
    world.insert(entity, layout);
    Ok(entity)
}

/// Decodes image bytes into the renderer's store under an id. The desktop
/// shell installs one; without it, images take their room and draw nothing.
#[derive(Clone, Copy)]
pub(crate) struct ImageLoader(pub fn(&mut World, u64, &[u8]));

/// Bytes already handed to the loader in this world, by id. Holding them
/// keeps their address, which is their id, from going to other bytes.
#[derive(Default)]
struct Loaded(HashMap<u64, crate::element::Bytes>);

/// Hand an image's bytes to the shell's loader the first time they are
/// shown in this world.
fn load_image(world: &mut World, source: &crate::element::ImageSource) {
    if let (Some(bytes), Some(load)) = (&source.bytes, world.local::<ImageLoader>().copied()) {
        if world.local::<Loaded>().is_none() {
            world.insert_local(Loaded::default());
        }
        let loaded = &mut world.local_mut::<Loaded>().expect("inserted above").0;
        if let std::collections::hash_map::Entry::Vacant(entry) = loaded.entry(source.id) {
            entry.insert(bytes.clone());
            (load.0)(world, source.id, bytes.get());
        }
    }
}

fn image_view(
    world: &mut World,
    parent: Entity,
    old: Option<Entity>,
    image: crate::element::Image,
) -> Result<Entity, UiError> {
    let valid = |n: f32| n.is_finite() && n > 0.0;
    if !valid(image.width) || !valid(image.height) || !image.radius.is_finite() {
        return Err(UiError::InvalidProps);
    }
    load_image(world, &image.source);
    let entity = match old {
        Some(entity) => entity,
        None => {
            if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                return Err(UiError::Stale);
            }
            let entity = world.spawn((Layout::column(),));
            set_parent(world, entity, parent);
            entity
        }
    };
    world.insert(
        entity,
        Layout {
            width: Size::Px(image.width),
            height: Size::Px(image.height),
            ..Layout::column()
        },
    );
    world.insert(
        entity,
        rndr_core::ImageView::new(image.source.id).with_radius(image.radius),
    );
    match image.label {
        Some(name) => {
            world.insert(
                entity,
                Semantics {
                    name: Some(name),
                    description: String::new(),
                    readonly: true,
                },
            );
            world.insert(entity, rndr_core::AccessMark(rndr_core::AccessRole::Image));
        }
        None => {
            world.remove::<Semantics>(entity);
            world.remove::<rndr_core::AccessMark>(entity);
        }
    }
    Ok(entity)
}

fn kind<A>(element: &Element<A>) -> Kind {
    match element {
        Element::Column(_) => Kind::Column,
        Element::Row(_) => Kind::Row,
        Element::Text(_) => Kind::Text,
        Element::Button(_) => Kind::Button,
        Element::TextField(_) => Kind::TextField,
        Element::SearchField(_) => Kind::SearchField,
        Element::FindBar(_) => Kind::FindBar,
        Element::MultiSelect(_) => Kind::MultiSelect,
        Element::Checkbox(_) => Kind::Checkbox,
        Element::Scroll(_) => Kind::Scroll,
        Element::Switch(_) => Kind::Switch,
        Element::Slider(s) if s.stepper => Kind::Number,
        Element::Slider(_) => Kind::Slider,
        Element::Range(_) => Kind::Range,
        Element::Canvas(_) => Kind::Canvas,
        Element::MonthPicker(_) => Kind::MonthPicker,
        Element::Select(c) => match c.look {
            Look::Popup => Kind::Select,
            Look::Radio => Kind::Radio,
            Look::Segmented => Kind::Segmented,
        },
        Element::ComboBox(_) => Kind::ComboBox,
        Element::Progress(_) => Kind::Progress,
        Element::Spinner(_) => Kind::Spinner,
        Element::ProgressRing(_) => Kind::Ring,
        Element::Skeleton(_) => Kind::Skeleton,
        Element::RollingNumber(_) => Kind::Rolling,
        Element::FlipCard(_) => Kind::FlipCard,
        Element::SplitFlap(_) => Kind::SplitFlap,
        Element::TextArea(_) => Kind::TextArea,
        Element::Tabs(_) => Kind::Tabs,
        Element::Tab(_) => Kind::Tab,
        Element::Accordion(_) => Kind::Accordion,
        Element::AccordionSection(_) => Kind::Column,
        Element::Composer(_) => Kind::Composer,
        Element::Dialog(_) => Kind::Dialog,
        Element::Card(_) => Kind::Card,
        Element::Callout(_) => Kind::Callout,
        Element::Sheet(_) => Kind::Sheet,
        Element::Toolbar(_) => Kind::Toolbar,
        Element::IconButton(_) => Kind::IconButton,
        Element::Toast(_) => Kind::Toast,
        Element::Menu(_) => Kind::Menu,
        Element::ContextMenu(_) => Kind::ContextMenu,
        Element::Shortcut(_) => Kind::Shortcut,
        Element::SettingsSection(_) => Kind::SettingsSection,
        Element::SettingsRow(_) => Kind::SettingsRow,
        Element::NavigationRow(_) => Kind::NavigationRow,
        Element::ShortcutRecorder(_) => Kind::ShortcutRecorder,
        Element::MenuItem(_) => Kind::MenuItem,
        Element::Divider => Kind::Divider,
        Element::Spacer(_) => Kind::Spacer,
        Element::Image(_) => Kind::Image,
        Element::Badge(_) => Kind::Badge,
        Element::Keybind(_) => Kind::Keybind,
        Element::HoverCard(_) => Kind::HoverCard,
        Element::List(_) => Kind::List,
        Element::Pages(_) => Kind::Pages,
        Element::Form(_) => Kind::Form,
        Element::DropZone(_) => Kind::DropZone,
        Element::Workspace(_) => Kind::Workspace,
        Element::CodeEditor(_) => Kind::CodeEditor,
        Element::Diff(_) => Kind::Diff,
        Element::DatePicker(_) => Kind::DatePicker,
        Element::MonthView(_) => Kind::MonthView,
        Element::HourGrid(_) => Kind::HourGrid,
        Element::CalendarEvent(_) => Kind::Column,
        Element::ColorPicker(_) => Kind::ColorPicker,
        Element::ColorWell(_) => Kind::ColorWell,
        Element::Inspector(_) => Kind::Inspector,
        Element::Avatar(_) => Kind::Avatar,
        Element::Avatars(_) => Kind::Avatars,
        Element::Conversation(_) => Kind::Conversation,
        Element::Message(_) => Kind::Column,
        Element::ImageZoom(_) => Kind::ImageZoom,
        Element::Group(_) | Element::Property(_) => Kind::Column,
        Element::Document(_) => Kind::Column,
        Element::Table(_) => Kind::Table,
        Element::TableColumn(_) => Kind::TableColumn,
        Element::Page(_) => Kind::Page,
        Element::Sidebar(_) => Kind::Sidebar,
        Element::SidebarSection(_) => Kind::SidebarSection,
        Element::SidebarItem(_) => Kind::SidebarItem,
        Element::Split(s) if s.vertical => Kind::SplitDown,
        Element::Split(_) => Kind::Split,
        Element::MenuBar(_) => Kind::MenuBar,
        Element::Palette(_) => Kind::Palette,
        Element::Tree(_) => Kind::Tree,
        Element::TreeBranch(_) | Element::TreeItem(_) => Kind::TreeNode,
    }
}

/// Size a button to its label. rndr_ui's button fills the width and wraps
/// its label, and inside a row that measures as no room at all: the label
/// disappears. Same workaround as grapheme-ui's; it belongs in rndr_ui.
fn hug(world: &mut World, entity: Entity) {
    if let Some(layout) = world.get_mut::<Layout>(entity) {
        layout.width = Size::Hug;
    }
    if let Some(label) = world.get_mut::<Label>(entity) {
        label.overflow = TextOverflow::Visible;
    }
    for child in children_of(world, entity) {
        hug(world, child);
    }
}

/// On a stack whose children come and go without fading.
struct Instant;
impl rndr_core::Component for Instant {}

/// Whether `entity` is somewhere inside an [`Instant`] stack.
fn is_instant(world: &World, entity: Entity) -> bool {
    world
        .get::<rndr_core::Parent>(entity)
        .is_some_and(|p| rndr_core::ancestor_with::<Instant>(world, p.entity).is_some())
}

/// Whether the label shows, and a colour for the part after the thumb, which
/// has none of its own and is hard to see.
fn slider_looks(world: &mut World, slider: rndr_ui::inputs::SliderHandle, label: bool) {
    let track = slider.track(world);
    for child in children_of(world, slider.root) {
        if Some(child) == track {
            continue;
        }
        if label {
            world.remove::<rndr_core::Hidden>(child);
        } else {
            world.insert(child, rndr_core::Hidden);
        }
    }
    let after = track.and_then(|track| children_of(world, track).pop());
    if let Some(after) = after {
        let line = UiStyle {
            background: Some(Token::StrongStroke.into()),
            corner: Some(Corner::Compact),
            ..UiStyle::default()
        };
        world.insert(after, UiRecipe(line));
    }
}

/// Fade `node` out. Core despawns it when the fade ends. One inside an
/// [`Instant`] stack goes at once.
fn retire(world: &mut World, node: Node) {
    // A palette's popup is not in the subtree that fades out.
    for_palettes(&node, &mut |entity| drop_palette(world, entity));
    if node.kind == Kind::Shortcut || node.kind == Kind::Palette {
        rndr_core::despawn(world, node.entity);
        return;
    }
    if node.kind == Kind::CodeEditor {
        // Its document closes with it; nothing fades.
        code::drop_editor(world, node.entity);
        return;
    }
    if node.kind == Kind::ContextMenu {
        // Nothing to fade; the parent stops answering at once.
        if let Some(parent) = world
            .get::<rndr_core::Parent>(node.entity)
            .map(|p| p.entity)
        {
            world.remove::<ContextTarget>(parent);
        }
        rndr_core::despawn(world, node.entity);
        return;
    }
    if node.kind == Kind::HoverCard {
        // The card floats outside the subtree that fades; it goes now.
        display::drop_card(world, node.entity);
    }
    if node.kind == Kind::Dialog {
        // Closing gives focus back; the dialog is not in its parent's
        // children to fade out with them.
        let _ = OverlayHandle { root: node.entity }.destroy(world);
        return;
    }
    if is_instant(world, node.entity) {
        drop_now(world, node);
    } else if world.is_alive(node.entity) {
        // Out of the tab order and the accessibility tree while it leaves.
        world.remove::<Focusable>(node.entity);
        if world.get::<LayoutMotion>(node.entity).is_some() {
            lift(world, node.entity);
        }
        motion::exit(world, node.entity, EXIT);
    }
}

/// Take a leaving row out of the flow where it is drawn, so the rows after it
/// glide into its place while it fades over them. Pointers pass through it.
fn lift(world: &mut World, entity: Entity) {
    let Some(parent) = world.get::<rndr_core::Parent>(entity).map(|p| p.entity) else {
        return;
    };
    let (Some(r), Some(p)) = (
        world.get::<rndr_core::Rect>(entity).copied(),
        world.get::<rndr_core::Rect>(parent).copied(),
    ) else {
        return;
    };
    world.insert(
        entity,
        rndr_core::Absolute {
            left: Some(r.x - p.x),
            top: Some(r.y - p.y),
            ..rndr_core::Absolute::default()
        },
    );
    world.remove::<LayoutMotion>(entity);
    // Clicks reach what moved in under it, not the ghost on top.
    world.insert(entity, rndr_core::IgnorePointer);
    if let Some(layout) = world.get_mut::<Layout>(entity) {
        layout.width = Size::Px(r.w);
        layout.height = Size::Px(r.h);
    }
}

/// Take a popped page out over the page under it, as `transition` says,
/// then let core despawn it. Anything floating outside it (dialogs, palette
/// popups) goes at once.
fn slide_away(world: &mut World, node: Node, transition: PageTransition) {
    for_palettes(&node, &mut |entity| drop_palette(world, entity));
    let mut stack: Vec<&Node> = node
        .slots
        .iter()
        .flat_map(|(_, slot)| slot_nodes(slot))
        .collect();
    while let Some(inner) = stack.pop() {
        if inner.kind == Kind::Dialog {
            let _ = OverlayHandle { root: inner.entity }.destroy(world);
        }
        if inner.kind == Kind::HoverCard {
            display::drop_card(world, inner.entity);
        }
        stack.extend(inner.slots.iter().flat_map(|(_, slot)| slot_nodes(slot)));
    }
    if !world.is_alive(node.entity) {
        return;
    }
    if world.has::<rndr_core::Hidden>(node.entity)
        || world.get::<rndr_core::Rect>(node.entity).is_none()
    {
        rndr_core::despawn(world, node.entity);
        return;
    }
    world.remove::<Focusable>(node.entity);
    if is_within_focus(world, node.entity) {
        rndr_core::release_focus(world);
    }
    lift(world, node.entity);
    if matches!(transition, PageTransition::Flip | PageTransition::Fold) {
        world.insert(node.entity, flip::Fit);
    }
    motion::exit(world, node.entity, page_transition(transition).1);
}

/// How long a page takes to turn or wipe in or out.
const PAGE_TURN: Anim = Anim::new(Curve::tween(0.45, Easing::EaseInOut));

/// How a pushed page comes in, how a popped one goes, and how the page
/// under a popped one comes back, for each [`PageTransition`]. Turns and
/// wipes keep the page opaque; the turn or the cut does the work.
fn page_transition(transition: PageTransition) -> (Transition, Transition, Transition) {
    use std::f32::consts::FRAC_PI_2;
    let turned = |t: Transition| {
        let t = t
            .with_backface(rndr_core::Backface::Hidden)
            .with_anim(PAGE_TURN);
        (t, t, Transition::fade())
    };
    match transition {
        PageTransition::Slide => (PUSH, PUSH, REVEAL),
        PageTransition::Fade => (Transition::fade(), Transition::fade(), Transition::fade()),
        // About the vertical middle, the right edge coming round.
        PageTransition::Flip => turned(Transition::flip_y(FRAC_PI_2)),
        // About the leading edge, like a book cover.
        PageTransition::Fold => turned(Transition::fold(motion::Hinge::Left, FRAC_PI_2)),
        PageTransition::Blinds => turned(Transition::blinds(8)),
        PageTransition::Iris => turned(Transition::iris()),
    }
}

/// The nodes directly in `slot`.
fn slot_nodes(slot: &Slot) -> Vec<&Node> {
    match slot {
        Slot::One(n) => vec![n],
        Slot::Rows(rows) => rows.iter().map(|(_, n)| n).collect(),
    }
}

/// Whether focus is in `entity`'s subtree.
fn is_within_focus(world: &World, entity: Entity) -> bool {
    world
        .resource::<rndr_core::Focus>()
        .and_then(|f| f.entity)
        .is_some_and(|f| is_within(world, f, entity))
}

/// Take `node` off screen now, without fading, with any dialog in it.
fn drop_now(world: &mut World, node: Node) {
    for_palettes(&node, &mut |entity| drop_palette(world, entity));
    let mut stack = vec![&node];
    let mut dialogs = Vec::new();
    while let Some(node) = stack.pop() {
        if node.kind == Kind::Dialog {
            dialogs.push(node.entity);
        }
        for (_, slot) in &node.slots {
            match slot {
                Slot::One(n) => stack.push(n),
                Slot::Rows(rows) => stack.extend(rows.iter().map(|(_, n)| n)),
            }
        }
    }
    for root in dialogs {
        let _ = OverlayHandle { root }.destroy(world);
    }
    rndr_core::despawn(world, node.entity);
}

/// The table row that `cell` sits in: the nearest ancestor that selects
/// and activates.
fn row_of(world: &World, cell: Entity) -> Option<Entity> {
    let mut at = cell;
    for _ in 0..6 {
        at = world.get::<rndr_core::Parent>(at)?.entity;
        if rndr_core::access_details(world, at).activate {
            return Some(at);
        }
    }
    None
}

/// Whether `entity` is `ancestor` or under it.
fn is_within(world: &World, mut entity: Entity, ancestor: Entity) -> bool {
    loop {
        if entity == ancestor {
            return true;
        }
        match world.get::<rndr_core::Parent>(entity) {
            Some(parent) => entity = parent.entity,
            None => return false,
        }
    }
}

/// Call `visit` with each palette in `node`, itself included.
fn for_palettes(node: &Node, visit: &mut dyn FnMut(Entity)) {
    if node.kind == Kind::Palette {
        visit(node.entity);
    }
    for (_, slot) in &node.slots {
        match slot {
            Slot::One(n) => for_palettes(n, visit),
            Slot::Rows(rows) => rows.iter().for_each(|(_, n)| for_palettes(n, visit)),
        }
    }
}

/// Take away the popup of the palette at `point`, giving focus back.
fn drop_palette(world: &mut World, point: Entity) {
    if let Some(PaletteOf(handle)) = world.get::<PaletteOf>(point).copied() {
        if handle.is_open(world) {
            palette::close(world, handle);
        }
        rndr_core::despawn(world, handle.root);
        world.remove::<PaletteOf>(point);
    }
}

fn retire_slot(world: &mut World, slot: Slot) {
    match slot {
        Slot::One(node) => retire(world, node),
        Slot::Rows(rows) => rows.into_iter().for_each(|(_, node)| retire(world, node)),
    }
}

fn is_leaving(world: &World, entity: Entity) -> bool {
    world
        .get::<motion::Motion>(entity)
        .is_some_and(motion::Motion::is_exiting)
}

/// Put `order` first among `parent`'s children in that order. A child that is
/// fading out stays after the child it followed, so it leaves from where it was.
fn place(world: &mut World, parent: Entity, order: &[Entity]) {
    let Some(current) = world.get::<Children>(parent).map(|c| c.list.clone()) else {
        return;
    };
    let wanted: HashSet<Entity> = order.iter().copied().collect();
    let mut after: HashMap<Option<Entity>, Vec<Entity>> = HashMap::new();
    let mut others = Vec::new();
    let mut anchor = None;
    for entity in current {
        if wanted.contains(&entity) {
            anchor = Some(entity);
        } else if is_leaving(world, entity) {
            after.entry(anchor).or_default().push(entity);
        } else {
            // Not ours: an app's own child under the same parent keeps its place at the end.
            others.push(entity);
        }
    }
    let mut next = after.remove(&None).unwrap_or_default();
    for entity in order {
        next.push(*entity);
        next.extend(after.remove(&Some(*entity)).unwrap_or_default());
    }
    // Leavers whose anchor left too.
    next.extend(after.into_values().flatten());
    next.extend(others);
    if let Some(children) = world.get_mut::<Children>(parent) {
        children.list = next;
    }
}

fn text_recipe(role: Typography) -> UiRecipe {
    let quiet = matches!(
        role,
        Typography::Secondary | Typography::Caption | Typography::Overline
    );
    UiRecipe(UiStyle {
        foreground: Some(
            if quiet {
                rndr_ui::Token::Secondary
            } else {
                rndr_ui::Token::Text
            }
            .into(),
        ),
        typography: Some(role),
        ..UiStyle::default()
    })
}

/// Apply `style`, undoing whatever `was` set that `style` no longer does.
fn apply_style(
    world: &mut World,
    entity: Entity,
    was: &Style,
    style: &Style,
    text: Option<Typography>,
) {
    if style.fill.is_some() || style.color.is_some() {
        world.insert(
            entity,
            UiStyle {
                background: style.fill,
                foreground: style.color,
                ..UiStyle::default()
            },
        );
    } else if was.fill.is_some() || was.color.is_some() {
        world.remove::<UiStyle>(entity);
    }
    match style.radius {
        Some(points) => world.insert(entity, Radius(points)),
        None if was.radius.is_some() => drop(world.remove::<Radius>(entity)),
        None => {}
    }
    match style.opacity {
        Some(amount) => world.insert(entity, Opacity(amount)),
        None if was.opacity.is_some() => drop(world.remove::<Opacity>(entity)),
        None => {}
    }
    if let (Some(role), true) = (text, style.size.is_some() || was.size.is_some()) {
        let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
        let mut font: TextStyle = theme.typography(role);
        if let Some(size) = style.size {
            font.size = size;
        }
        world.insert(entity, font);
    }
}

/// An empty point out of `parent`'s flow, for a node that draws nothing.
fn point(world: &mut World, parent: Entity) -> Entity {
    let entity = world.spawn((
        Layout {
            width: Size::Px(0.0),
            height: Size::Px(0.0),
            ..Layout::column()
        },
        rndr_core::Absolute {
            left: Some(0.0),
            top: Some(0.0),
            right: None,
            bottom: None,
        },
        rndr_core::IgnorePointer,
    ));
    set_parent(world, entity, parent);
    entity
}

/// The id of the menu item at `path` inside its outermost menu, the same
/// each time the view is built.
pub(crate) fn item_id(path: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    hasher.finish()
}

/// rndr_ui's entries for a menu's children, and what each item sends.
/// Items with keys go in `keys` as their path in the menu, their keys and
/// their id.
fn menu_entries<A: Clone>(
    slots: &[crate::tree::Slot<A>],
    path: &str,
    platform: Platform,
    picks: &mut HashMap<u64, A>,
    keys: &mut Vec<(String, String, u64)>,
) -> Result<Vec<MenuEntry>, UiError> {
    let mut entries = Vec::new();
    for slot in slots {
        let at = join(path, slot.name);
        match &slot.content {
            Content::One(view) => entries.push(menu_entry(view, &at, platform, picks, keys)?),
            Content::Rows(rows) => {
                for (key, view) in &rows.list {
                    let at = join(&at, &key.to_string());
                    entries.push(menu_entry(view, &at, platform, picks, keys)?);
                }
            }
        }
    }
    Ok(entries)
}

fn menu_entry<A: Clone>(
    view: &View<A>,
    path: &str,
    platform: Platform,
    picks: &mut HashMap<u64, A>,
    keys: &mut Vec<(String, String, u64)>,
) -> Result<MenuEntry, UiError> {
    Ok(match &view.element {
        Element::MenuItem(item) => {
            let id = item_id(path);
            let mut entry = UiMenuItem::new(id, item.label.clone())
                .enabled(item.enabled && item.on_pick.is_some());
            let shown = item
                .keys
                .as_deref()
                .and_then(|k| crate::keys::parse(k).ok());
            if let Some(shortcut) = &item.shortcut {
                entry = entry.shortcut(shortcut.clone());
            } else if let Some(strokes) = &shown {
                entry = entry.shortcut(crate::keys::shown(strokes, platform));
            }
            if let Some(k) = &item.keys {
                keys.push((path.to_string(), k.clone(), id));
            }
            if let Some(checked) = item.checked {
                entry = entry.checked(checked);
            }
            if item.danger {
                entry = entry.danger();
            }
            if let Some(action) = item.on_pick.clone().filter(|_| item.enabled) {
                picks.insert(id, action);
            }
            MenuEntry::Item(entry)
        }
        Element::Divider => MenuEntry::Separator,
        Element::Text(text) => MenuEntry::Group(text.content.clone()),
        Element::Menu(menu) if menu.enabled => {
            let entries = menu_entries(&menu.slots, path, platform, picks, keys)?;
            MenuEntry::submenu(menu.label.clone(), entries)
        }
        // A context menu belongs to a container, not inside another menu.
        Element::ContextMenu(_) => return Err(UiError::InvalidProps),
        // rndr_ui has no disabled submenu row; a disabled item says the same.
        Element::Menu(menu) => {
            MenuEntry::Item(UiMenuItem::new(item_id(path), menu.label.clone()).enabled(false))
        }
        _ => return Err(UiError::InvalidProps),
    })
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{path}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::element::{Column, Image};
    use crate::tree::IntoView;

    static LOADS: AtomicUsize = AtomicUsize::new(0);
    fn count(_: &mut World, _: u64, _: &[u8]) {
        LOADS.fetch_add(1, Ordering::SeqCst);
    }

    static PNG: &[u8] = b"not really a png";

    fn view(images: usize) -> View<()> {
        let mut column = Column::new();
        for (i, name) in ["a", "b", "c"].into_iter().take(images).enumerate() {
            let image = Image::new(PNG).width(10.0 + i as f32);
            column = column.child(name, image);
        }
        column.into_view()
    }

    #[test]
    fn the_same_bytes_are_loaded_once_per_world() {
        let mut world = World::new();
        world.insert_local(ImageLoader(count));
        let root = world.spawn((Layout::column(),));
        let mut tree = Tree::new();
        tree.sync(&mut world, root, view(3));
        tree.sync(&mut world, root, view(2));
        tree.sync(&mut world, root, view(3));
        assert_eq!(LOADS.load(Ordering::SeqCst), 1, "three images, three syncs");
        assert!(tree.problems.is_empty());
    }
}
