//! A tiled pane workspace: drag a tab onto another pane to move it, or onto a
//! pane's edge to split. Each tab's content lives in a stable view that moves
//! with it. Ctrl/Cmd+Alt+arrows move between panes; Ctrl/Cmd+Shift+Enter
//! maximizes the active pane.
//!
//! Dividers rest on thirds and the middle: flick one and it lands on the
//! next. A terminal sheet peeks from the bottom; drag its grabber or flick
//! it open, or Tab to it and use the arrow keys. While a tab is dragged its
//! strip closes the slot it left and opens a gap where it would land.
//!
//! `--capture PATH` writes a 2x PNG; `--drag` captures mid-drag, with the
//! gap showing where the tab would land; `--flick` writes a strip of a
//! divider flick and the terminal sheet opening.
use rndr::ui::{
    self,
    panes::{PaneId, PaneTree, Workspace, WorkspaceEvent, WorkspaceEventKind, WorkspaceProps},
    sheet::{Sheet, SheetHandle, SheetProps},
    split::PaneFill,
    tabs::{SplitDirection, TabId, TabSpec},
    Typography, UiId,
};
use rndr::*;

const W: f32 = 980.;
const H: f32 = 600.;

struct Screen {
    host: Entity,
    tree: PaneTree,
    active: PaneId,
    workspace: Option<rndr::ui::panes::WorkspaceHandle>,
    terminal: Option<SheetHandle>,
}

fn tree() -> PaneTree {
    PaneTree::single(
        vec![
            TabSpec::new(1, "zsh").icon(Icon::Folder),
            TabSpec::new(2, "build"),
            TabSpec::new(3, "server logs"),
            TabSpec::new(4, "notes.md").icon(Icon::File),
        ],
        TabId(1),
    )
    .and_then(|t| t.split(TabId(3), PaneId(1), SplitDirection::Right))
    .and_then(|t| {
        let right = t.pane_of(TabId(3))?;
        t.split(TabId(4), right, SplitDirection::Below)
    })
    .expect("layout")
}

fn content(id: TabId) -> &'static str {
    match id.0 {
        1 => "~/rndr on medousa/effects\n$ cargo test -p rndr_ui\n   Compiling rndr_ui v0.7.0\n    Finished test profile\ntest result: ok. 1664 passed",
        2 => "$ cargo build --release\n   Compiling rndr_render\n   Compiling rndr\n    Finished release",
        3 => "12:04:01 GET /api/sessions 200 3ms\n12:04:02 ws connect pane=3\n12:04:05 GET /api/layout 200 1ms\n12:04:09 ws ping",
        _ => "# Notes\n- panes keep live views on move\n- drop cue on edges\n- maximize with ⇧⌘↩",
    }
}

fn mount(w: &mut World) {
    let (host, tree, active) = {
        let s = w.resource::<Screen>().unwrap();
        (s.host, s.tree.clone(), s.active)
    };
    let h = Workspace::mount(
        w,
        host,
        UiId(1),
        WorkspaceProps {
            // Clear sash panes, with each pane its own glass slab.
            fill: PaneFill::Transparent,
            pane_appearance: Some(ui::SurfaceAppearance::glass(
                Material::glass().roughness(0.3),
                ui::Token::Content,
            )),
            ..WorkspaceProps::new("Workspace").detents([1. / 3., 0.5, 2. / 3.])
        },
        &tree,
        active,
    )
    .unwrap();
    w.resource_mut::<Screen>().unwrap().workspace = Some(h);
    // Content is mounted once per tab into its view; it moves with the tab.
    for pane in tree.panes() {
        for tab in &pane.tabs {
            let view = h.view(w, tab.id).unwrap();
            if children_of(w, view).is_empty() {
                w.insert(
                    view,
                    Padding {
                        top: 12.,
                        right: 14.,
                        bottom: 12.,
                        left: 14.,
                    },
                );
                ui::text(w, view, content(tab.id), Typography::Code).unwrap();
            }
        }
    }
}

fn update(w: &mut World) {
    let mut dirty = false;
    // Keyboard: move between panes, maximize the active one.
    let fired = w
        .resource::<KeymapFired>()
        .map(|f| f.actions.clone())
        .unwrap_or_default();
    let (handle, active) = {
        let s = w.resource::<Screen>().unwrap();
        (s.workspace, s.active)
    };
    if let Some(h) = handle {
        for action in fired {
            let direction = match action.as_str() {
                "pane-left" => Some(SplitDirection::Left),
                "pane-right" => Some(SplitDirection::Right),
                "pane-up" => Some(SplitDirection::Above),
                "pane-down" => Some(SplitDirection::Below),
                "pane-maximize" => {
                    let _ = h.toggle_maximize(w, active);
                    None
                }
                _ => None,
            };
            if let Some(direction) = direction {
                h.focus_neighbor(w, direction);
            }
        }
    }
    for e in events::<WorkspaceEvent>(w).to_vec() {
        let s = w.resource_mut::<Screen>().unwrap();
        match e.kind {
            WorkspaceEventKind::Changed(tree) => {
                if tree.pane(s.active).is_none() {
                    s.active = tree.panes()[0].id;
                }
                s.tree = tree;
                dirty = true;
            }
            WorkspaceEventKind::Activated { pane, .. } => {
                s.active = pane;
                dirty = true;
            }
            WorkspaceEventKind::CloseRequested { tab } => {
                if let Some(next) = s.tree.close_tab(tab) {
                    s.tree = next;
                    if s.tree.pane(s.active).is_none() {
                        s.active = s.tree.panes()[0].id;
                    }
                    dirty = true;
                }
            }
        }
    }
    if dirty {
        mount(w);
    }
}

fn build() -> App {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    ui::apply_theme_bridge(
        w,
        ui::UiTheme {
            appearance: ui::Appearance::Dark,
            ..Default::default()
        },
    );
    let host = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 14.,
            ..Layout::column()
        },
        Gradient::Linear {
            angle: -0.9,
            stops: vec![
                GradientStop::new(0., Color::rgb(0.11, 0.17, 0.27)),
                GradientStop::new(0.5, Color::rgb(0.18, 0.34, 0.42)),
                GradientStop::new(1., Color::rgb(0.36, 0.26, 0.42)),
            ],
        },
        Color::rgb(0.18, 0.3, 0.4),
    ));
    w.insert_resource(Screen {
        host,
        tree: tree(),
        active: PaneId(1),
        workspace: None,
        terminal: None,
    });
    let mut keymap = Keymap::default();
    for (action, key) in [
        ("pane-left", NamedKey::ArrowLeft),
        ("pane-right", NamedKey::ArrowRight),
        ("pane-up", NamedKey::ArrowUp),
        ("pane-down", NamedKey::ArrowDown),
    ] {
        keymap.bind(KeyBinding::new(
            action,
            [Keystroke::named(key).primary().alt()],
        ));
    }
    keymap.bind(KeyBinding::new(
        "pane-maximize",
        [Keystroke::named(NamedKey::Enter).primary().shift()],
    ));
    w.insert_resource(keymap);
    mount(w);
    // A terminal sheet that peeks from the bottom and opens to half or most
    // of the window.
    let terminal = Sheet::mount(
        w,
        host,
        UiId(2),
        SheetProps::new("Terminal", H - 60.).detents([40., 260., H - 60.]),
    )
    .unwrap();
    ui::text(
        w,
        terminal.content,
        "$ rndr-mux attach --session main\nattached: 4 panes, 1 terminal\n$ ",
        Typography::Code,
    )
    .unwrap();
    w.resource_mut::<Screen>().unwrap().terminal = Some(terminal);
    app.add_system(Schedule::Update, update);
    app
}

fn pointer(app: &mut App, at: [f32; 2], press: bool) {
    app.world_mut().resource_mut::<Input>().unwrap().pointer = Pointer {
        position: at,
        press_at: press.then_some(at),
        pressed: press,
        down: true,
        button: PointerButton::Left,
        ..Pointer::default()
    };
    app.update();
}

fn moved(app: &mut App, clock: &ManualClock, at: [f32; 2], down: bool) {
    app.world_mut().resource_mut::<Input>().unwrap().pointer = Pointer {
        position: at,
        down,
        released: !down,
        button: PointerButton::Left,
        ..Pointer::default()
    };
    clock.advance(std::time::Duration::from_millis(16));
    app.update();
}

/// A divider flick and the terminal opening, as a strip of three frames.
fn flick(app: &mut App, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let clock = std::sync::Arc::new(ManualClock::new());
    app.set_clock(clock.clone());
    for _ in 0..3 {
        moved(app, &clock, [W - 4., 4.], false);
    }
    let (h, terminal) = {
        let s = app.world().resource::<Screen>().unwrap();
        (s.workspace.unwrap(), s.terminal.unwrap())
    };
    // The divider is just right of the first pane.
    let left = *app
        .world()
        .get::<Rect>(h.strip(app.world(), PaneId(1)).unwrap().root)
        .unwrap();
    let mut at = [left.x + left.w + 4., left.y + left.h * 0.5];
    clock.advance(std::time::Duration::from_millis(16));
    pointer(app, at, true);
    for _ in 0..4 {
        at[0] += 26.;
        moved(app, &clock, at, true);
    }
    let mut exporter = rndr::Exporter::new()?;
    let (fw, fh) = (2 * W as u32, 2 * H as u32);
    let mut strip = Vec::new();
    let mut shoot = |app: &mut App| -> Result<(), Box<dyn std::error::Error>> {
        let frame = rndr_paint::frame(app);
        let image = exporter.render_frame(Some(app.world()), &frame, fw, fh, 2.)?;
        strip.extend_from_slice(&image.rgba);
        Ok(())
    };
    shoot(app)?;
    moved(app, &clock, at, false);
    terminal.open_to(app.world_mut(), 1);
    for _ in 0..12 {
        moved(app, &clock, [W - 4., 4.], false);
    }
    shoot(app)?;
    for _ in 0..90 {
        moved(app, &clock, [W - 4., 4.], false);
    }
    shoot(app)?;
    let image = rndr::RgbaImage {
        width: fw,
        height: fh * 3,
        rgba: strip,
    };
    std::fs::write(path, rndr::encode_png(&image)?)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if let (Some(i), true) = (
        args.iter().position(|a| a == "--capture"),
        args.iter().any(|a| a == "--flick"),
    ) {
        return flick(&mut app, args.get(i + 1).ok_or("capture path required")?);
    }
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        for _ in 0..3 {
            app.update();
        }
        if args.iter().any(|a| a == "--drag") {
            // Pick up "build" and hover the right edge of the logs pane.
            let w = app.world();
            let screen = w.resource::<Screen>().unwrap();
            let h = screen.workspace.unwrap();
            let logs = screen.tree.pane_of(TabId(3)).unwrap();
            let tab = h.strip(w, PaneId(1)).unwrap().tab(w, TabId(2)).unwrap();
            let body = *w.get::<Rect>(h.strip(w, logs).unwrap().body).unwrap();
            let t = *w.get::<Rect>(tab).unwrap();
            let from = [t.x + t.w * 0.5, t.y + t.h * 0.5];
            let to = [body.x + body.w - 10., body.y + body.h * 0.5];
            pointer(&mut app, from, true);
            pointer(&mut app, [to[0] - 40., to[1]], false);
            pointer(&mut app, to, false);
            app.update();
        }
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr::Exporter::new()?;
        let image =
            exporter.render_frame(Some(app.world()), &frame, 2 * W as u32, 2 * H as u32, 2.)?;
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Panes".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(app: &mut App, key: NamedKey, shift: bool) {
        let mac = cfg!(target_os = "macos");
        app.world_mut().resource_mut::<Input>().unwrap().keys = vec![KeyEvent::named(
            key,
            Modifiers {
                super_key: mac,
                ctrl: !mac,
                alt: !shift,
                shift,
            },
        )];
        app.update();
        app.update();
        app.update();
    }

    #[test]
    fn shortcuts_move_between_panes_and_maximize() {
        let mut app = build();
        for _ in 0..3 {
            app.update();
        }
        let first = app.world().resource::<Screen>().unwrap().active;
        press(&mut app, NamedKey::ArrowRight, false);
        let now = app.world().resource::<Screen>().unwrap().active;
        assert_ne!(now, first, "moved right");
        press(&mut app, NamedKey::Enter, true);
        let h = app.world().resource::<Screen>().unwrap().workspace.unwrap();
        assert_eq!(h.maximized(app.world()), Some(now));
    }
}
