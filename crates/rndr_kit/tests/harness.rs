//! Scripts drive a screen through core's input, and failures say where and why.

use rndr_kit::{view, Harness, UiConsumer, View};

#[derive(Default)]
struct Notes {
    draft: String,
    notes: Vec<String>,
}

#[derive(Clone)]
enum Act {
    Draft(String),
    Save(String),
    Clear,
}

impl UiConsumer for Notes {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 8,
            draft: TextField(
                "Note",
                value = &self.draft,
                on_change = Draft,
                on_submit = Save,
            ),
            notes: for (i, note) in self.notes.iter().enumerate() {
                Text(note, key = i)
            },
            clear: if !self.notes.is_empty() {
                Button("Clear", on_press = Clear)
            },
        }
    }

    fn handle(&mut self, action: Act) {
        match action {
            Act::Draft(text) => self.draft = text,
            Act::Save(text) => {
                self.notes.push(text);
                self.draft.clear();
            }
            Act::Clear => self.notes.clear(),
        }
    }
}

#[test]
fn a_script_types_presses_and_checks() {
    let mut ui = Harness::build(Notes::default(), (320.0, 240.0), |_| {});
    let printed = ui
        .run(
            "# a comment line
             type draft one
             key enter
             type draft \"two words\"
             key enter
             expect notes/1 \"two words\"   # and a trailing comment
             expect draft value=\"\"
             press clear
             wait 600
             gone notes/0
             gone clear
             tree",
        )
        .unwrap();
    assert!(ui.screen().notes.is_empty());
    assert!(printed.starts_with("Column gap=8 @0,0 320x"), "{printed}");
    assert!(
        printed.contains("draft: TextField \"Note\" value=\"\""),
        "{printed}"
    );
}

#[test]
fn keys_move_the_caret_before_typing() {
    let mut ui = Harness::new(Notes::default());
    ui.run("type draft ac\nkey left\ntype draft b\nkey home\ntype draft >")
        .unwrap();
    assert_eq!(ui.screen().draft, ">abc");
}

#[test]
fn the_tree_marks_nodes_with_no_room() {
    let ui = Harness::build(Notes::default(), (0.0, 0.0), |_| {});
    assert!(ui.tree().contains("(empty)"), "{}", ui.tree());
    let mut ui = Harness::new(Notes::default());
    assert!(!ui.run("tree").unwrap().contains("(empty)"));
}

#[test]
fn failures_name_the_line_and_what_is_there() {
    let mut ui = Harness::new(Notes::default());
    let fail = |ui: &mut Harness<Notes>, script: &str| ui.run(script).unwrap_err().to_string();

    let error = fail(&mut ui, "type draft a\nkey enter\npress notes/0/x");
    assert_eq!(
        error,
        "line 3: `press notes/0/x`: nothing at `notes/0/x`; there is notes/0"
    );
    let near = fail(&mut ui, "press clera");
    assert!(near.ends_with("there is clear, draft, notes/…"), "{near}");
    assert!(fail(&mut ui, "press notes/0").contains("can't be pressed"));
    assert!(fail(&mut ui, "type clear hi").contains("not a text field"));
    assert!(fail(&mut ui, "key hyper+a").contains("`hyper` is not a modifier"));
    assert!(fail(&mut ui, "key f13").contains("no key `f13`"));
    assert!(fail(&mut ui, "wait soon").contains("not a number"));
    assert!(fail(&mut ui, "click clear").contains("no command `click`"));
    assert!(fail(&mut ui, "expect notes/0 b").contains("does not contain `b`"));
    assert!(fail(&mut ui, "gone notes/0").contains("still on screen"));
    assert!(fail(&mut ui, "snap a.png").contains("needs the `desktop` feature"));
}

#[derive(Default)]
struct Settings {
    dark: bool,
    volume: f64,
    lines: Vec<u32>,
}

#[derive(Clone)]
enum Setting {
    Dark(bool),
    Volume(f64),
}

impl UiConsumer for Settings {
    type Action = Setting;

    #[view]
    fn view(&self) -> View<Setting> {
        Column {
            height: Fill,
            dark: Switch("Dark mode", checked = self.dark, on_change = Dark),
            volume: Slider("Volume", value = self.volume, step = 5, on_change = Volume),
            log: Scroll {
                lines: for n in &self.lines {
                    Text("Line {n}", key = *n)
                },
            },
        }
    }

    fn handle(&mut self, action: Setting) {
        match action {
            Setting::Dark(on) => self.dark = on,
            Setting::Volume(level) => self.volume = level,
        }
    }
}

#[test]
fn switches_and_sliders_go_through_their_widgets() {
    let mut ui = Harness::build(Settings::default(), (320.0, 240.0), |_| {});
    ui.run(
        "press dark
         expect dark [checked]
         set volume 42
         expect volume value=40
         press dark
         set volume 1000",
    )
    .unwrap();
    assert!(!ui.screen().dark);
    assert_eq!(ui.screen().volume, 100.0, "clamped to the range");
    let error = ui.run("set dark 3").unwrap_err();
    assert!(error.to_string().contains("not a slider"), "{error}");
}

#[test]
fn a_scroll_fills_the_rest_and_clips_what_overflows() {
    let lines = (0..40).collect();
    let mut ui = Harness::build(
        Settings {
            lines,
            ..Settings::default()
        },
        (320.0, 240.0),
        |_| {},
    );
    ui.frame();
    let tree = ui.tree();
    let log = tree.lines().find(|l| l.contains("log: Scroll")).unwrap();
    let height: f32 = log
        .rsplit('x')
        .next()
        .and_then(|h| h.parse().ok())
        .unwrap_or_else(|| panic!("{log}"));
    // The switch and slider take one line each; the log gets the rest.
    assert!(
        height > 120.0 && height < 240.0,
        "bounded by the window: {log}"
    );
    assert!(tree.contains("[39] Text \"Line 39\""), "{tree}");
}

#[test]
fn the_wheel_moves_a_scroll() {
    let lines = (0..40).collect();
    let mut ui = Harness::build(
        Settings {
            lines,
            ..Settings::default()
        },
        (320.0, 240.0),
        |_| {},
    );
    ui.frame();
    let port = rndr_kit::entity::<Settings>(ui.app().world(), "log").unwrap();
    let first = rndr_kit::entity::<Settings>(ui.app().world(), "log/lines/0").unwrap();
    let top =
        |ui: &mut Harness<Settings>| ui.app().world().get::<rndr_core::Rect>(first).unwrap().y;
    let before = top(&mut ui);
    let port_rect = *ui.app().world().get::<rndr_core::Rect>(port).unwrap();
    let input = ui
        .app()
        .world_mut()
        .resource_mut::<rndr_core::Input>()
        .unwrap();
    input.pointer.position = [port_rect.x + 10.0, port_rect.y + 10.0];
    input.scroll = [0.0, -120.0];
    ui.wait(300);
    let after = top(&mut ui);
    assert!(after < before, "content moved up: {before} -> {after}");
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Theme {
    Light,
    Dark,
    Auto,
}

struct Prefs {
    theme: Theme,
}

#[derive(Clone)]
enum Pref {
    Theme(Theme),
    Reset,
}

impl UiConsumer for Prefs {
    type Action = Pref;

    #[view]
    fn view(&self) -> View<Pref> {
        Column {
            height: Fill,
            theme: Select(
                "Theme",
                options = [
                    (Theme::Light, "Light"),
                    (Theme::Dark, "Dark"),
                    (Theme::Auto, "Auto"),
                ],
                selected = self.theme,
                on_change = Theme,
            ),
            line: Divider,
            push: Spacer,
            bar: Row {
                left: Text("Prefs"),
                rule: Divider,
                push: Spacer,
                reset: Button("Reset", on_press = Reset),
            },
        }
    }

    fn handle(&mut self, action: Pref) {
        match action {
            Pref::Theme(theme) => self.theme = theme,
            Pref::Reset => self.theme = Theme::Auto,
        }
    }
}

#[test]
fn a_select_picks_through_its_popup() {
    let mut ui = Harness::build(Prefs { theme: Theme::Auto }, (320.0, 240.0), |_| {});
    ui.run("choose theme Dark\nexpect theme selected=\"Dark\"")
        .unwrap();
    assert_eq!(ui.screen().theme, Theme::Dark);
    ui.run("choose theme \"Light\"").unwrap();
    assert_eq!(ui.screen().theme, Theme::Light);
    let error = ui.run("choose theme Sepia").unwrap_err();
    assert!(error.to_string().contains("no option \"Sepia\""), "{error}");
}

#[test]
fn dividers_and_spacers_follow_their_container() {
    let mut ui = Harness::build(Prefs { theme: Theme::Auto }, (320.0, 240.0), |_| {});
    ui.frame();
    let world = ui.app().world();
    let rect = |path: &str| {
        *world
            .get::<rndr_core::Rect>(rndr_kit::entity::<Prefs>(world, path).unwrap())
            .unwrap()
    };
    let (line, push, bar) = (rect("line"), rect("push"), rect("bar"));
    assert_eq!((line.w, line.h), (320.0, 1.0), "across the column");
    assert!(
        push.h > 50.0 && push.w == 0.0,
        "takes the column's room: {push:?}"
    );
    assert!(bar.y + bar.h > 230.0, "pushed to the bottom: {bar:?}");
    let (rule, gap, reset) = (rect("bar/rule"), rect("bar/push"), rect("bar/reset"));
    assert_eq!(rule.w, 1.0, "down the row");
    assert!(rule.h > 10.0, "as tall as the row: {rule:?}");
    assert!(gap.w > 100.0, "takes the row's room: {gap:?}");
    let left = rect("bar/left");
    assert!(
        left.w < gap.w,
        "text reads at its own width; the spacer gets the rest: {left:?} {gap:?}"
    );
    assert!(reset.x + reset.w > 310.0, "pushed to the end: {reset:?}");
}

static ICON: &[u8] = b"bytes the harness never decodes";

struct Gallery {
    named: bool,
}

impl UiConsumer for Gallery {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Column {
            logo: if self.named {
                Image(ICON, width = 32, height = 24, label = "Logo")
            } else {
                Image(ICON, width = 32, height = 24)
            },
            bad: Image(rndr_kit::ImageId(7), width = 0),
        }
    }

    fn handle(&mut self, _: ()) {}
}

#[test]
fn an_image_takes_its_size_and_a_label_makes_it_heard() {
    let mut ui = Harness::build(Gallery { named: true }, (320.0, 240.0), |_| {});
    let world = ui.app().world();
    let logo = rndr_kit::entity::<Gallery>(world, "logo").unwrap();
    let rect = world.get::<rndr_core::Rect>(logo).unwrap();
    assert_eq!((rect.w, rect.h), (32.0, 24.0));
    let name = world
        .get::<rndr_core::Semantics>(logo)
        .and_then(|s| s.name.clone());
    assert_eq!(name.as_deref(), Some("Logo"));
    let problems = rndr_kit::problems::<Gallery>(world);
    assert_eq!(problems.len(), 1, "a zero width is refused");
    assert_eq!(problems[0].path, "bad");

    rndr_kit::update::<Gallery, _>(ui.app().world_mut(), |g| g.named = false);
    let world = ui.app().world();
    assert!(
        world.get::<rndr_core::Semantics>(logo).is_none(),
        "decoration is silent"
    );
    assert!(world.get::<rndr_core::AccessMark>(logo).is_none());
}
