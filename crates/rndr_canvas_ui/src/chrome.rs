//! Controls that float over the canvas, in the manner of a whiteboard:
//! a dock of tools along the bottom, history and zoom in the bottom-left
//! corner, a compact style panel in the top-right, and a context menu on
//! a secondary click. The canvas shows through around them, with a dot
//! grid and a minimap of the board in the bottom-right corner (which a
//! button beside the zoom controls hides), and the camera glides when a
//! control moves it.
//!
//! Mount over the container that holds the canvas's [`SurfaceSlot`], then
//! each frame call [`dispatch`] for action intents, [`drive`] for the
//! context menu, and [`refresh`] after [`crate::view::update`]. The older
//! [`crate::panels`] remain for hosts that want a fixed toolbar and side
//! panel instead.
//!
//! [`SurfaceSlot`]: rndr_core::SurfaceSlot

use crate::editor::{StyleChange, Tool};
use crate::view::CanvasView;
use rndr_canvas::{Camera, SceneIndex, Vec2};
use rndr_core::light::Elevation;
use rndr_core::*;
use rndr_ui::controls::{
    Button as UiButton, ButtonProps, ButtonVariant, HostIntent, IconButton, ToolbarContentWidth,
};
use rndr_ui::menu::{open_menu, MenuAt, MenuEntry, MenuItem, MenuPicked};
use rndr_ui::{SurfaceAppearance, Token, UiId, UiTheme};
use std::collections::HashMap;

/// What a control does.
#[derive(Debug, Clone, PartialEq)]
pub enum ChromeAction {
    Tool(Tool),
    Undo,
    Redo,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ZoomFit,
    ZoomSelection,
    Delete,
    Duplicate,
    Group,
    Ungroup,
    Forward,
    Backward,
    Lock,
    SelectAll,
    Style(StyleChange),
    /// Open the menu of shapes that do not have their own dock button.
    MoreShapes,
    Copy,
    Cut,
    Paste,
    /// Show or hide the board overview.
    Minimap,
    /// Open the page menu.
    Pages,
    /// Show the page with this id.
    Page(String),
    AddPage,
    /// Delete the page shown, with everything on it.
    DeletePage,
    /// Open a field for the shown page's name.
    RenamePage,
    /// Move the shown page one place earlier.
    MovePageUp,
    /// Move the shown page one place later.
    MovePageDown,
}

/// Shape tools reached through the dock's "More shapes" menu.
pub const MORE_SHAPES: [Tool; 4] = [Tool::Triangle, Tool::Diamond, Tool::Star, Tool::Hexagon];

/// Colours offered for strokes and fills.
pub const PALETTE: [(&str, &str); 8] = [
    ("Black", "#1e1e1e"),
    ("Grey", "#868e96"),
    ("Red", "#e03131"),
    ("Orange", "#f08c00"),
    ("Green", "#2f9e44"),
    ("Blue", "#1971c2"),
    ("Violet", "#7048e8"),
    ("White", "#ffffff"),
];

const SIZES: [(&str, f64, f64); 4] = [
    ("S", 1.0, 16.0),
    ("M", 2.0, 24.0),
    ("L", 4.0, 36.0),
    ("XL", 8.0, 64.0),
];

fn icon_of(tool: Tool) -> Icon {
    match tool {
        Tool::Select => Icon::MousePointer2,
        Tool::Hand => Icon::Hand,
        Tool::Pen => Icon::Pencil,
        Tool::Highlighter => Icon::PenLine,
        Tool::Laser => Icon::Zap,
        Tool::Eraser => Icon::Eraser,
        Tool::Rectangle => Icon::Square,
        Tool::Ellipse => Icon::Circle,
        Tool::Star => Icon::Star,
        Tool::Triangle | Tool::Diamond | Tool::Hexagon => Icon::Shapes,
        Tool::Line => Icon::Minus,
        Tool::Arrow => Icon::MoveUpRight,
        Tool::Text => Icon::Type,
        Tool::Frame => Icon::Frame,
    }
}

/// Retained chrome. Inserted by [`mount`].
#[derive(Clone)]
pub struct Chrome {
    slot: Entity,
    dock: Entity,
    history: Entity,
    views: Entity,
    strokes: Entity,
    fills: Entity,
    sizes: Entity,
    texts: Entity,
    actions_row: Entity,
    actions: HashMap<u64, ChromeAction>,
    menu: Option<(Entity, HashMap<u64, ChromeAction>)>,
    /// The dock's "More shapes" button, which its menu opens below.
    more: Option<Entity>,
    /// The row holding the page button, top-left.
    pages: Entity,
    /// The page button, which the page menu opens below.
    pages_button: Option<Entity>,
    /// The open rename popover: its overlay and name field.
    rename: Option<(rndr_ui::OverlayHandle, Entity)>,
    shown: Option<String>,
}

/// A colour chip in the style panel.
#[derive(Clone)]
struct Swatch {
    colour: String,
    fill: bool,
}
impl Component for Swatch {}

fn glass(world: &mut World, e: Entity, radius: f32) {
    world.insert(
        e,
        SurfaceAppearance::glass(Material::glass().roughness(0.35), Token::Overlay),
    );
    world.insert(e, Radius(radius));
    world.insert(e, CornerSmoothing::CONTINUOUS);
    world.insert(e, Elevation(10.0));
}

fn container(world: &mut World, parent: Entity, layout: Layout, at: Absolute) -> Entity {
    let e = world.spawn((layout, at));
    set_parent(world, e, parent);
    e
}

/// A plain row, for chips and icon buttons.
fn plain(world: &mut World, parent: Entity) -> Entity {
    let e = world.spawn((
        Layout {
            gap: rndr_ui::Space::X4.points(),
            ..Layout::row()
        },
        Align {
            items: Items::Center,
            ..Align::default()
        },
    ));
    set_parent(world, e, parent);
    e
}

/// A row of buttons sized to their labels, `available` points wide.
fn row(world: &mut World, parent: Entity, id: u64, available: f32) -> Entity {
    match rndr_ui::controls::Toolbar::mount(world, parent, UiId(id), available) {
        Ok(h) => h.root,
        Err(_) => {
            let e = world.spawn((Layout {
                gap: rndr_ui::Space::X4.points(),
                ..Layout::row()
            },));
            set_parent(world, e, parent);
            e
        }
    }
}

fn caption(world: &mut World, parent: Entity, text: &str) {
    let _ = rndr_ui::text(world, parent, text, rndr_ui::Typography::Secondary);
}

/// Mount the chrome over `stage`, the container holding the canvas slot.
/// The canvas must already be installed with [`crate::view::install`].
pub fn mount(world: &mut World, stage: Entity) {
    let Some(slot_id) = world.resource::<CanvasView>().map(|v| v.slot) else {
        return;
    };
    let Some(slot) = world.entities_with::<SurfaceSlot>().into_iter().find(|e| {
        world
            .get::<SurfaceSlot>(*e)
            .is_some_and(|s| s.id == slot_id)
    }) else {
        return;
    };
    // A secondary click on the canvas opens the context menu.
    world.insert(slot, ContextTarget);
    if let Some(view) = world.resource_mut::<CanvasView>() {
        view.grid = true;
        view.minimap = true;
    }
    // Bottom: the tool dock, centred in a band that lets the canvas take
    // presses around it.
    let band = container(
        world,
        stage,
        Layout {
            width: Size::Fill,
            ..Layout::row()
        },
        Absolute {
            left: Some(0.0),
            right: Some(0.0),
            bottom: Some(16.0),
            ..Absolute::default()
        },
    );
    world.insert(band, Align::center());
    world.insert(band, PointerPassThrough);
    let dock = world.spawn((Layout {
        padding: 6.0, // design-lint: Dock inset matching its 14-point glass corner.
        gap: rndr_ui::Space::X2.points(),
        ..Layout::row()
    },));
    set_parent(world, dock, band);
    glass(world, dock, 14.0);
    world.insert(
        dock,
        Semantics {
            name: Some("Tools".into()),
            ..Default::default()
        },
    );
    world.insert(dock, AccessMark(AccessRole::Group));
    // Bottom-left: history and zoom.
    let history = container(
        world,
        stage,
        Layout {
            padding: 6.0, // design-lint: Same inset as the tool dock.
            gap: rndr_ui::Space::X2.points(),
            ..Layout::row()
        },
        Absolute {
            left: Some(16.0),
            bottom: Some(16.0),
            ..Absolute::default()
        },
    );
    glass(world, history, 12.0);
    let history_root = history;
    let history = row(world, history_root, 0x6368_0006, 320.0);
    // The minimap switch sits beside the toolbar in a plain row: it is an
    // icon toggle, not a toolbar command.
    let views = plain(world, history_root);
    world.insert(
        history_root,
        Semantics {
            name: Some("History and zoom".into()),
            ..Default::default()
        },
    );
    world.insert(history_root, AccessMark(AccessRole::Group));
    // Top-left: the page menu.
    let pages_root = container(
        world,
        stage,
        Layout {
            padding: rndr_ui::Space::X4.points(),
            ..Layout::row()
        },
        Absolute {
            left: Some(16.0),
            top: Some(16.0),
            ..Absolute::default()
        },
    );
    glass(world, pages_root, 12.0);
    world.insert(
        pages_root,
        Semantics {
            name: Some("Pages".into()),
            ..Default::default()
        },
    );
    world.insert(pages_root, AccessMark(AccessRole::Group));
    let pages = row(world, pages_root, 0x6368_0007, 180.0);
    // Top-right: the style panel.
    let style = container(
        world,
        stage,
        Layout {
            width: Size::Px(248.0),
            padding: rndr_ui::Space::X12.points(),
            gap: rndr_ui::Space::X8.points(),
            ..Layout::column()
        },
        Absolute {
            right: Some(16.0),
            top: Some(16.0),
            ..Absolute::default()
        },
    );
    glass(world, style, 14.0);
    world.insert(
        style,
        Semantics {
            name: Some("Style".into()),
            ..Default::default()
        },
    );
    world.insert(style, AccessMark(AccessRole::Group));
    caption(world, style, "Colour");
    let strokes = plain(world, style);
    caption(world, style, "Fill");
    let fills = plain(world, style);
    caption(world, style, "Stroke");
    let sizes = row(world, style, 0x6368_0003, 224.0);
    caption(world, style, "Text");
    let texts = row(world, style, 0x6368_0004, 224.0);
    let actions_row = plain(world, style);
    world.insert_resource(Chrome {
        slot,
        dock,
        history,
        views,
        strokes,
        fills,
        sizes,
        texts,
        actions_row,
        actions: HashMap::new(),
        menu: None,
        more: None,
        pages,
        pages_button: None,
        rename: None,
        shown: None,
    });
    refresh(world);
}

fn signature(view: &CanvasView) -> String {
    let m = view.editor.mutation();
    format!(
        "{}|{:?}|{:?}|{:?}|{}|{:.4}|{}|{:?}",
        m.document.revision,
        view.editor.tool(),
        view.editor.selection(),
        view.editor.style,
        m.can_undo as u8 + 2 * m.can_redo as u8,
        view.editor.camera.zoom,
        view.minimap,
        view.editor.page().map(|p| &p.id),
    )
}

struct Mounter<'a> {
    world: &'a mut World,
    actions: &'a mut HashMap<u64, ChromeAction>,
}

impl Mounter<'_> {
    fn icon(
        &mut self,
        parent: Entity,
        id: u64,
        icon: Icon,
        name: &str,
        action: ChromeAction,
        (on, enabled): (bool, bool),
    ) -> Option<Entity> {
        let mut props = ButtonProps::new(name, HostIntent::Command(id));
        props.variant = if on {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Quiet
        };
        props.enabled = enabled;
        let h = IconButton::icon(self.world, parent, UiId(id), icon, name, props).ok()?;
        self.world.insert(h.root, SelectedState(on));
        self.actions.insert(id, action);
        Some(h.root)
    }

    fn text(
        &mut self,
        parent: Entity,
        id: u64,
        label: &str,
        name: &str,
        action: ChromeAction,
        on: bool,
    ) -> Option<Entity> {
        let mut props = ButtonProps::new(label, HostIntent::Command(id));
        props.name = Some(name.into());
        props.variant = if on {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Quiet
        };
        let h = UiButton::mount(self.world, parent, UiId(id), props).ok()?;
        // Sized to its label, as in a toolbar.
        self.world.insert(h.root, ToolbarContentWidth);
        self.world.insert(h.root, SelectedState(on));
        self.actions.insert(id, action);
        Some(h.root)
    }
}

fn swatch(
    world: &mut World,
    parent: Entity,
    colour: &str,
    name: &str,
    fill: bool,
    on: bool,
    theme: &UiTheme,
) {
    let existing = children_of(world, parent).into_iter().find(|e| {
        world
            .get::<Swatch>(*e)
            .is_some_and(|s| s.colour == colour && s.fill == fill)
    });
    let chip = existing.unwrap_or_else(|| {
        let chip = world.spawn((
            Layout {
                width: Size::Px(22.0),
                height: Size::Px(22.0),
                ..Layout::column()
            },
            Radius(if fill { 6.0 } else { 11.0 }),
            crate::paint::parse_color(colour),
            Button::new("rndr-canvas:swatch"),
            Focusable,
        ));
        world.insert(chip, ReleaseActivation);
        world.insert(chip, AccessMark(AccessRole::Button));
        world.insert(
            chip,
            Semantics {
                name: Some(name.into()),
                ..Default::default()
            },
        );
        world.insert(
            chip,
            Swatch {
                colour: colour.into(),
                fill,
            },
        );
        world.insert(chip, ActivationHandler(on_swatch));
        set_parent(world, chip, parent);
        chip
    });
    world.insert(chip, SelectedState(on));
    world.insert(
        chip,
        Border {
            color: if on {
                theme.color(Token::Accent)
            } else {
                theme.color(Token::SubtleStroke)
            },
            width: if on { 2.0 } else { 1.0 },
        },
    );
}

fn on_swatch(world: &mut World, chip: Entity) {
    let Some(s) = world.get::<Swatch>(chip).cloned() else {
        return;
    };
    if let Some(view) = world.resource_mut::<CanvasView>() {
        view.editor.apply_style(if s.fill {
            StyleChange::Fill(s.colour)
        } else {
            StyleChange::Stroke(s.colour)
        });
    }
}

/// The style the panel shows: the first selected object's, where it has
/// one, over the style new objects get.
fn shown_style(view: &CanvasView) -> crate::editor::Style {
    let mut style = view.editor.style.clone();
    let Some(first) = view.editor.selection().first() else {
        return style;
    };
    let nodes = view.editor.shown_nodes();
    let Some(node) = nodes.iter().find(|n| &n.id == first) else {
        return style;
    };
    match &node.content {
        rndr_canvas::Content::Shape {
            fill,
            stroke,
            stroke_width,
            ..
        } => {
            style.fill = fill.clone();
            style.stroke = stroke.clone();
            style.stroke_width = *stroke_width;
        }
        rndr_canvas::Content::Ink { color, .. } => style.stroke = color.clone(),
        rndr_canvas::Content::Text {
            color, font_size, ..
        } => {
            style.stroke = color.clone();
            style.font_size = *font_size;
        }
        _ => {}
    }
    style
}

/// Bring the controls in step with the editor: the active tool, the
/// selection's style, history and zoom.
pub fn refresh(world: &mut World) {
    let Some(view) = world.resource::<CanvasView>() else {
        return;
    };
    let shown = signature(view);
    let tool = view.editor.tool();
    let style = shown_style(view);
    let selected = !view.editor.selection().is_empty();
    let grouped = view.editor.selection().len() > 1;
    let can_undo = view.editor.mutation().can_undo;
    let can_redo = view.editor.mutation().can_redo;
    let zoom = view.editor.camera.zoom;
    let minimap = view.minimap;
    let view_page = view.editor.page().map(|p| p.name.clone());
    let Some(mut chrome) = world.resource::<Chrome>().cloned() else {
        return;
    };
    if chrome.shown.as_deref() == Some(shown.as_str()) {
        world.insert_resource(chrome);
        return;
    }
    chrome.shown = Some(shown);
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let mut actions = std::mem::take(&mut chrome.actions);
    {
        let mut m = Mounter {
            world,
            actions: &mut actions,
        };
        for (i, t) in Tool::ALL.into_iter().enumerate() {
            if MORE_SHAPES.contains(&t) {
                continue;
            }
            let name = format!("{} ({})", t.label(), t.key().to_ascii_uppercase());
            m.icon(
                chrome.dock,
                100 + i as u64,
                icon_of(t),
                &name,
                ChromeAction::Tool(t),
                (t == tool, true),
            );
            // The other shapes follow the ellipse, behind one button that
            // shows the one in use.
            if t == Tool::Ellipse {
                let picked = MORE_SHAPES.contains(&tool);
                chrome.more = m.icon(
                    chrome.dock,
                    130,
                    if picked { icon_of(tool) } else { Icon::Shapes },
                    if picked { tool.label() } else { "More shapes" },
                    ChromeAction::MoreShapes,
                    (picked, true),
                );
            }
        }
        m.icon(
            chrome.history,
            200,
            Icon::Undo2,
            "Undo",
            ChromeAction::Undo,
            (false, can_undo),
        );
        m.icon(
            chrome.history,
            201,
            Icon::Redo2,
            "Redo",
            ChromeAction::Redo,
            (false, can_redo),
        );
        m.icon(
            chrome.history,
            202,
            Icon::Minus,
            "Zoom out",
            ChromeAction::ZoomOut,
            (false, true),
        );
        let percent = format!("{}%", (zoom * 100.0).round());
        m.text(
            chrome.history,
            203,
            &percent,
            "Reset zoom to 100%",
            ChromeAction::ZoomReset,
            false,
        );
        m.icon(
            chrome.history,
            204,
            Icon::Plus,
            "Zoom in",
            ChromeAction::ZoomIn,
            (false, true),
        );
        m.icon(
            chrome.history,
            205,
            Icon::Maximize2,
            "Zoom to fit",
            ChromeAction::ZoomFit,
            (false, true),
        );
        let page = view_page.as_deref().unwrap_or("Page 1");
        chrome.pages_button = m.text(
            chrome.pages,
            210,
            page,
            &format!("Page: {page}. Open the page menu"),
            ChromeAction::Pages,
            false,
        );
        m.icon(
            chrome.views,
            206,
            Icon::Map,
            "Minimap",
            ChromeAction::Minimap,
            (minimap, true),
        );
        let fill_none = style.fill == "transparent";
        m.icon(
            chrome.fills,
            300,
            Icon::X,
            "No fill",
            ChromeAction::Style(StyleChange::Fill("transparent".into())),
            (fill_none, true),
        );
        for (i, (label, width, font)) in SIZES.into_iter().enumerate() {
            let on = (style.stroke_width - width).abs() < 1e-9;
            m.text(
                chrome.sizes,
                310 + i as u64,
                label,
                &format!("Stroke {label}"),
                ChromeAction::Style(StyleChange::StrokeWidth(width)),
                on,
            );
            let on = (style.font_size - font).abs() < 1e-9;
            m.text(
                chrome.texts,
                320 + i as u64,
                label,
                &format!("Text {label}"),
                ChromeAction::Style(StyleChange::FontSize(font)),
                on,
            );
        }
        for (i, (icon, name, action, enabled)) in [
            (Icon::Copy, "Duplicate", ChromeAction::Duplicate, selected),
            (Icon::Trash2, "Delete", ChromeAction::Delete, selected),
            (Icon::Group, "Group", ChromeAction::Group, grouped),
            (Icon::Ungroup, "Ungroup", ChromeAction::Ungroup, selected),
            (
                Icon::ArrowUp,
                "Bring forward",
                ChromeAction::Forward,
                selected,
            ),
            (
                Icon::ArrowDown,
                "Send backward",
                ChromeAction::Backward,
                selected,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            m.icon(
                chrome.actions_row,
                400 + i as u64,
                icon,
                name,
                action,
                (false, enabled),
            );
        }
    }
    chrome.actions = actions;
    for (name, colour) in PALETTE {
        swatch(
            world,
            chrome.strokes,
            colour,
            name,
            false,
            style.stroke == colour,
            &theme,
        );
    }
    for (name, colour) in PALETTE.iter().take(7) {
        swatch(
            world,
            chrome.fills,
            colour,
            &format!("{name} fill"),
            true,
            style.fill == *colour,
            &theme,
        );
    }
    if selected {
        world.remove::<Hidden>(chrome.actions_row);
    } else {
        world.insert(chrome.actions_row, Hidden);
    }
    world.insert_resource(chrome);
}

fn viewport(world: &World) -> [f32; 2] {
    world
        .resource::<CanvasView>()
        .and_then(|v| crate::view::slot_rect(world, v.slot))
        .map_or([800.0, 600.0], |r| [r.w, r.h])
}

/// Run `action` on the installed canvas.
pub fn run(world: &mut World, action: ChromeAction) {
    let edit = match action {
        ChromeAction::MoreShapes => {
            open_shapes(world);
            return;
        }
        ChromeAction::Pages => {
            open_pages(world);
            return;
        }
        ChromeAction::RenamePage => {
            open_rename(world);
            return;
        }
        ChromeAction::Copy => Some(crate::view::ClipboardEdit::Copy),
        ChromeAction::Cut => Some(crate::view::ClipboardEdit::Cut),
        ChromeAction::Paste => Some(crate::view::ClipboardEdit::Paste),
        _ => None,
    };
    if let Some(edit) = edit {
        crate::view::clipboard(world, edit);
        return;
    }
    let size = viewport(world);
    let measure = crate::paint::EngineMeasure::from_world(world);
    let Some(view) = world.resource_mut::<CanvasView>() else {
        return;
    };
    let centre = Vec2::new(f64::from(size[0]) / 2.0, f64::from(size[1]) / 2.0);
    let camera = view.editor.camera;
    // Camera moves glide; everything else goes straight to the editor.
    let fit = |view: &mut CanvasView, selection: bool| -> Camera {
        let before = view.editor.camera;
        match &measure {
            Some(m) if selection => view.editor.zoom_to_selection(size, m),
            Some(m) => view.editor.zoom_to_fit(size, m),
            None if selection => view
                .editor
                .zoom_to_selection(size, &rndr_canvas::text::EstimateMeasure),
            None => view
                .editor
                .zoom_to_fit(size, &rndr_canvas::text::EstimateMeasure),
        }
        let after = view.editor.camera;
        view.editor.camera = before;
        after
    };
    let e = &mut view.editor;
    match action {
        ChromeAction::Tool(t) => e.set_tool(t),
        ChromeAction::Undo => {
            e.undo();
        }
        ChromeAction::Redo => {
            e.redo();
        }
        ChromeAction::ZoomIn => view.glide_to(camera.zoom_at(centre, camera.zoom * 1.25)),
        ChromeAction::ZoomOut => view.glide_to(camera.zoom_at(centre, camera.zoom * 0.8)),
        ChromeAction::ZoomReset => view.glide_to(camera.zoom_at(centre, 1.0)),
        ChromeAction::Minimap => view.minimap = !view.minimap,
        ChromeAction::Page(id) => {
            e.set_page(&id);
        }
        ChromeAction::AddPage => {
            e.add_page(None);
        }
        ChromeAction::DeletePage => {
            if let Some(id) = e.page().map(|p| p.id.clone()) {
                e.delete_page(&id);
            }
        }
        ChromeAction::MovePageUp | ChromeAction::MovePageDown => {
            let shown = e.page().map(|p| p.id.clone());
            let at = shown
                .as_ref()
                .and_then(|id| e.pages().iter().position(|p| &p.id == id));
            if let (Some(id), Some(at)) = (shown, at) {
                let to = if action == ChromeAction::MovePageUp {
                    at.checked_sub(1)
                } else {
                    Some(at + 1)
                };
                if let Some(to) = to {
                    e.move_page(&id, to);
                }
            }
        }
        ChromeAction::ZoomFit => {
            let to = fit(view, false);
            view.glide_to(to);
        }
        ChromeAction::ZoomSelection => {
            let to = fit(view, true);
            view.glide_to(to);
        }
        ChromeAction::Delete => {
            e.delete_selection();
        }
        ChromeAction::Duplicate => {
            e.duplicate();
        }
        ChromeAction::Group => {
            e.group();
        }
        ChromeAction::Ungroup => {
            e.ungroup();
        }
        ChromeAction::Forward => {
            e.arrange(true);
        }
        ChromeAction::Backward => {
            e.arrange(false);
        }
        ChromeAction::Lock => {
            for id in e.selection().to_vec() {
                e.toggle_locked(&id);
            }
        }
        ChromeAction::SelectAll => {
            let ids: Vec<String> = e
                .nodes()
                .iter()
                .filter(|n| n.parent_id.is_none() && n.visible && !n.locked)
                .map(|n| n.id.clone())
                .collect();
            e.select(&ids);
        }
        ChromeAction::MoreShapes
        | ChromeAction::Pages
        | ChromeAction::RenamePage
        | ChromeAction::Copy
        | ChromeAction::Cut
        | ChromeAction::Paste => {}
        ChromeAction::Style(change) => {
            e.apply_style(change);
        }
    }
}

/// Apply an action intent from one of the chrome's controls. Returns false
/// for intents that belong to someone else.
pub fn dispatch(world: &mut World, request: &ActionIntent) -> bool {
    let Some(HostIntent::Command(id)) = rndr_ui::controls::host_intent(world, request) else {
        return false;
    };
    let Some(action) = world
        .resource::<Chrome>()
        .and_then(|c| c.actions.get(&id).cloned())
    else {
        return false;
    };
    run(world, action);
    true
}

/// The page menu, below the page button: every page (the shown one
/// checked), then adding a page and deleting the shown one.
fn open_pages(world: &mut World) {
    let Some(anchor) = world.resource::<Chrome>().and_then(|c| c.pages_button) else {
        return;
    };
    let Some(view) = world.resource::<CanvasView>() else {
        return;
    };
    let pages = view.editor.pages().to_vec();
    let shown = view.editor.page().map(|p| p.id.clone());
    let mut items = HashMap::new();
    let mut list: Vec<MenuEntry> = Vec::new();
    if pages.is_empty() {
        let mut item = MenuItem::new(960, "Page 1");
        item.checked = Some(true);
        list.push(MenuEntry::from(item));
    }
    for (i, page) in pages.iter().enumerate() {
        let id = 960 + i as u64;
        items.insert(id, ChromeAction::Page(page.id.clone()));
        let mut item = MenuItem::new(id, page.name.clone());
        item.checked = Some(shown.as_deref() == Some(page.id.as_str()));
        list.push(MenuEntry::from(item));
    }
    list.push(MenuEntry::Separator);
    items.insert(1090, ChromeAction::AddPage);
    list.push(MenuEntry::from(MenuItem::new(1090, "New page")));
    items.insert(1092, ChromeAction::RenamePage);
    list.push(MenuEntry::from(MenuItem::new(1092, "Rename page…")));
    let at = shown
        .as_ref()
        .and_then(|id| pages.iter().position(|p| &p.id == id));
    items.insert(1093, ChromeAction::MovePageUp);
    let mut up = MenuItem::new(1093, "Move page up");
    up.enabled = at.is_some_and(|i| i > 0);
    list.push(MenuEntry::from(up));
    items.insert(1094, ChromeAction::MovePageDown);
    let mut down = MenuItem::new(1094, "Move page down");
    down.enabled = at.is_some_and(|i| i + 1 < pages.len());
    list.push(MenuEntry::from(down));
    items.insert(1091, ChromeAction::DeletePage);
    let mut delete = MenuItem::new(1091, "Delete page");
    delete.danger = true;
    delete.enabled = pages.len() > 1;
    list.push(MenuEntry::from(delete));
    if let Ok(handle) = open_menu(world, anchor, MenuAt::Below, &list) {
        if let Some(chrome) = world.resource_mut::<Chrome>() {
            chrome.menu = Some((handle.root, items));
        }
    }
}

/// A popover below the page button with the shown page's name selected in
/// a field. Enter renames the page; Escape or a press outside leaves it.
fn open_rename(world: &mut World) {
    let Some(anchor) = world.resource::<Chrome>().and_then(|c| c.pages_button) else {
        return;
    };
    close_rename(world);
    let name = world
        .resource::<CanvasView>()
        .and_then(|v| v.editor.page().map(|p| p.name.clone()))
        .unwrap_or_else(|| "Page 1".into());
    let Ok(overlay) = rndr_ui::Popover::new(world, anchor, "Rename page") else {
        return;
    };
    // The same face as the other floating controls.
    let _ = overlay.set_appearance(
        world,
        Some(SurfaceAppearance::glass(
            Material::glass().roughness(0.35),
            Token::Overlay,
        )),
    );
    if let Some(layout) = world.get_mut::<Layout>(overlay.root) {
        layout.width = Size::Px(240.0);
        layout.padding = rndr_ui::Space::X12.points();
        layout.gap = 6.0; // design-lint: Caption-to-field spacing of the page name popover.
    }
    caption(world, overlay.root, "Page name");
    let field = world.spawn((
        Layout {
            width: Size::Fill,
            min_height: 32.0,
            padding: rndr_ui::Space::X8.points(),
            ..Layout::column()
        },
        Label::new(name.clone()),
        TextField,
        CapturesKeys,
        Focusable,
        AccessMark(AccessRole::TextInput),
    ));
    world.insert(
        field,
        Semantics {
            name: Some("Page name".into()),
            ..Default::default()
        },
    );
    world.insert(
        field,
        rndr_ui::UiRecipe(rndr_ui::UiStyle {
            background: Some(Token::Content.into()),
            foreground: Some(Token::Text.into()),
            corner: Some(rndr_ui::Corner::Control),
            typography: Some(rndr_ui::Typography::Label),
            ..rndr_ui::UiStyle::default()
        }),
    );
    // The whole name is selected, so typing replaces it.
    world.insert(
        field,
        Caret {
            index: name.len(),
            anchor: 0,
        },
    );
    set_parent(world, field, overlay.root);
    if overlay.open(world, Some(field)).is_ok() {
        if let Some(chrome) = world.resource_mut::<Chrome>() {
            chrome.rename = Some((overlay, field));
        }
    }
}

fn close_rename(world: &mut World) {
    let Some((overlay, _)) = world.resource_mut::<Chrome>().and_then(|c| c.rename.take()) else {
        return;
    };
    let _ = overlay.destroy(world);
}

/// Renames the page when the field is submitted, and retires the popover
/// once it closes.
fn drive_rename(world: &mut World) {
    let Some((overlay, field)) = world.resource::<Chrome>().and_then(|c| c.rename) else {
        return;
    };
    let submitted = events::<Submitted>(world)
        .iter()
        .find(|s| s.entity == field)
        .map(|s| s.text.trim().to_string());
    if let Some(name) = submitted {
        if !name.is_empty() {
            if let Some(view) = world.resource_mut::<CanvasView>() {
                view.editor.rename_shown_page(&name);
            }
        }
        close_rename(world);
        return;
    }
    let closed = events::<rndr_ui::OverlayClosed>(world)
        .iter()
        .any(|c| c.root == overlay.root);
    if closed || !overlay.is_open(world) {
        close_rename(world);
    }
}

/// The "More shapes" menu, below its dock button.
fn open_shapes(world: &mut World) {
    let Some(anchor) = world.resource::<Chrome>().and_then(|c| c.more) else {
        return;
    };
    let mut items = HashMap::new();
    let list: Vec<MenuEntry> = MORE_SHAPES
        .into_iter()
        .enumerate()
        .map(|(i, t)| {
            let id = 950 + i as u64;
            items.insert(id, ChromeAction::Tool(t));
            let mut item = MenuItem::new(id, t.label());
            item.shortcut = Some(t.key().to_ascii_uppercase().to_string());
            MenuEntry::from(item)
        })
        .collect();
    if let Ok(handle) = open_menu(world, anchor, MenuAt::Below, &list) {
        if let Some(chrome) = world.resource_mut::<Chrome>() {
            chrome.menu = Some((handle.root, items));
        }
    }
}

/// Open the context menu on a secondary click over the canvas, selecting
/// what is under the pointer first, and run what is picked.
pub fn drive(world: &mut World) {
    let Some(slot) = world.resource::<Chrome>().map(|c| c.slot) else {
        return;
    };
    drive_rename(world);
    let picks: Vec<MenuPicked> = events::<MenuPicked>(world).to_vec();
    let menu = world.resource::<Chrome>().and_then(|c| c.menu.clone());
    if let Some((root, items)) = menu {
        for pick in picks.iter().filter(|p| p.menu == root) {
            if let Some(action) = items.get(&pick.item).cloned() {
                run(world, action);
            }
        }
    }
    let presses: Vec<SecondaryPress> = events::<SecondaryPress>(world)
        .iter()
        .copied()
        .filter(|p| p.entity == slot)
        .collect();
    let Some(press) = presses.last().copied() else {
        return;
    };
    let rect = world.get::<Rect>(slot).copied().unwrap_or_default();
    if let Some(view) = world.resource_mut::<CanvasView>() {
        let point = view.editor.camera.view_to_scene(Vec2::new(
            f64::from(press.at[0] - rect.x),
            f64::from(press.at[1] - rect.y),
        ));
        let nodes = view.editor.nodes();
        let hit = SceneIndex::new(&nodes)
            .hit(point, 4.0 / view.editor.camera.zoom)
            .map(|n| n.id.clone());
        match hit {
            Some(id) if !view.editor.selection().contains(&id) => view.editor.select(&[id]),
            None if !press.keyboard => view.editor.select(&[]),
            _ => {}
        }
    }
    let selected = world
        .resource::<CanvasView>()
        .is_some_and(|v| !v.editor.selection().is_empty());
    let entries: Vec<(&str, Option<&str>, ChromeAction)> = if selected {
        vec![
            ("Cut", Some("Ctrl+X"), ChromeAction::Cut),
            ("Copy", Some("Ctrl+C"), ChromeAction::Copy),
            ("Paste", Some("Ctrl+V"), ChromeAction::Paste),
            ("Duplicate", Some("Ctrl+D"), ChromeAction::Duplicate),
            ("Delete", Some("Del"), ChromeAction::Delete),
            ("Group", Some("Ctrl+G"), ChromeAction::Group),
            ("Ungroup", Some("Ctrl+Shift+G"), ChromeAction::Ungroup),
            ("Bring forward", Some("]"), ChromeAction::Forward),
            ("Send backward", Some("["), ChromeAction::Backward),
            ("Lock or unlock", None, ChromeAction::Lock),
            ("Zoom to selection", None, ChromeAction::ZoomSelection),
        ]
    } else {
        vec![
            ("Paste", Some("Ctrl+V"), ChromeAction::Paste),
            ("Select all", Some("Ctrl+A"), ChromeAction::SelectAll),
            ("Zoom to fit", None, ChromeAction::ZoomFit),
            ("Zoom to 100%", None, ChromeAction::ZoomReset),
        ]
    };
    let mut items = HashMap::new();
    let list: Vec<MenuEntry> = entries
        .into_iter()
        .enumerate()
        .map(|(i, (label, shortcut, action))| {
            let id = 900 + i as u64;
            items.insert(id, action);
            let mut item = MenuItem::new(id, label);
            item.shortcut = shortcut.map(str::to_owned);
            MenuEntry::from(item)
        })
        .collect();
    if let Ok(handle) = open_menu(world, slot, MenuAt::Point(press.at), &list) {
        if let Some(chrome) = world.resource_mut::<Chrome>() {
            chrome.menu = Some((handle.root, items));
        }
    }
}
