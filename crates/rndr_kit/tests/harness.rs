//! Scripts drive a screen through core's input, and failures say where and why.

use std::time::Duration;

use rndr_kit::{view, Cx, Harness, UiConsumer, View};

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

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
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
    assert!(fail(&mut ui, "key f99").contains("no key `f99`"));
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

    fn handle(&mut self, action: Setting, _: &mut Cx<Self>) {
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

    fn handle(&mut self, action: Pref, _: &mut Cx<Self>) {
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

    fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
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

struct Inbox {
    mail: Vec<(u32, String, bool)>,
    selected: Option<u32>,
    opened: Vec<u32>,
    selections: usize,
}

#[derive(Clone)]
enum Mail {
    Read(u32, bool),
    Select(u32),
    Open(u32),
}

impl UiConsumer for Inbox {
    type Action = Mail;

    #[view]
    fn view(&self) -> View<Mail> {
        Column {
            height: Fill,
            list: List {
                label: "Inbox",
                row_height: 32,
                selected: self.selected,
                on_select: Select,
                on_activate: Open,
                rows: for (id, subject, read) in &self.mail {
                    Row {
                        key: *id,
                        subject: Text(subject),
                        done: Checkbox("Read", checked = *read, on_change = Read(*id)),
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Mail, _: &mut Cx<Self>) {
        match action {
            Mail::Read(id, read) => self.mail[id as usize].2 = read,
            Mail::Select(id) => {
                self.selections += 1;
                self.selected = Some(id);
            }
            Mail::Open(id) => self.opened.push(id),
        }
    }
}

fn inbox() -> Harness<Inbox> {
    let mail = (0..10_000)
        .map(|i| (i, format!("Message {i}"), false))
        .collect();
    let inbox = Inbox {
        mail,
        selected: None,
        opened: Vec::new(),
        selections: 0,
    };
    let mut ui = Harness::build(inbox, (320.0, 240.0), |_| {});
    ui.frame();
    ui
}

#[test]
fn a_list_mounts_only_the_rows_in_view() {
    let mut ui = inbox();
    let world = ui.app().world();
    assert!(rndr_kit::entity::<Inbox>(world, "list/rows/0/subject").is_some());
    assert!(rndr_kit::entity::<Inbox>(world, "list/rows/9999").is_none());
    let labels = world.entities_with::<rndr_core::Label>().len();
    assert!(labels < 200, "ten thousand rows, {labels} labels on screen");
    assert!(rndr_kit::problems::<Inbox>(world).is_empty());
}

#[test]
fn controls_in_a_row_send_and_the_row_updates() {
    let mut ui = inbox();
    ui.run("press list/rows/3/done\nexpect list/rows/3/done [checked]")
        .unwrap();
    assert!(ui.screen().mail[3].2);
    let world = ui.app().world();
    let done = rndr_kit::entity::<Inbox>(world, "list/rows/3/done").unwrap();
    let checked = world.get::<rndr_core::Semantics>(done).is_some();
    assert!(checked, "the checkbox in row 3 is still the one on screen");
}

#[test]
fn a_row_selects_once_and_enter_opens_it() {
    let mut ui = inbox();
    ui.run("press list/rows/5").unwrap();
    ui.wait(100);
    assert_eq!(ui.screen().selected, Some(5));
    assert_eq!(
        ui.screen().selections,
        1,
        "the app's own selection does not echo"
    );
    ui.run("key enter").unwrap();
    assert_eq!(ui.screen().opened, [5]);
}

#[test]
fn the_wheel_brings_later_rows_into_view() {
    let mut ui = inbox();
    let list = rndr_kit::entity::<Inbox>(ui.app().world(), "list").unwrap();
    let rect = *ui.app().world().get::<rndr_core::Rect>(list).unwrap();
    let input = ui
        .app()
        .world_mut()
        .resource_mut::<rndr_core::Input>()
        .unwrap();
    input.pointer.position = [rect.x + 20.0, rect.y + 20.0];
    input.scroll = [0.0, -3200.0];
    ui.wait(300);
    let world = ui.app().world();
    assert!(
        rndr_kit::entity::<Inbox>(world, "list/rows/0").is_none(),
        "scrolled away"
    );
    let later = (90..130)
        .any(|i| rndr_kit::entity::<Inbox>(world, &format!("list/rows/{i}/done")).is_some());
    assert!(later, "rows around 100 are on screen");
}

#[test]
#[ignore = "timing probe: cargo test --release -- --ignored --nocapture"]
fn probe_list_update_cost() {
    for n in [100u32, 1_000, 10_000] {
        let mail = (0..n).map(|i| (i, format!("Message {i}"), false)).collect();
        let inbox = Inbox {
            mail,
            selected: None,
            opened: Vec::new(),
            selections: 0,
        };
        let mut ui = Harness::build(inbox, (320.0, 240.0), |_| {});
        ui.frame();
        let start = std::time::Instant::now();
        for i in 0..20 {
            ui.press(&format!("list/rows/{}/done", i % 5)).unwrap();
        }
        let per = start.elapsed() / 20;
        let idle = std::time::Instant::now();
        for _ in 0..20 {
            ui.frame();
        }
        println!(
            "{n:>6} rows: {per:?} per update, {:?} per idle frame",
            idle.elapsed() / 20
        );
    }
}

struct Checkout {
    shipping: u8,
    pay: &'static str,
    sent: Option<f32>,
}

#[derive(Clone)]
enum Order {
    Ship(u8),
    Pay(&'static str),
}

impl UiConsumer for Checkout {
    type Action = Order;

    #[view]
    fn view(&self) -> View<Order> {
        Column {
            gap: 8,
            ship: Radio(
                "Shipping",
                options = [(0, "Standard"), (1, "Express"), (2, "Pickup")],
                selected = self.shipping,
                on_change = Ship,
            ),
            pay: Segmented(
                "Pay with",
                options = [("card", "Card"), ("cash", "Cash")],
                selected = self.pay,
                on_change = Pay,
            ),
            sending: Progress("Sending", value = self.sent),
            wait: if self.sent.is_none() {
                Spinner("Waiting", size = 16)
            },
        }
    }

    fn handle(&mut self, action: Order, _: &mut Cx<Self>) {
        match action {
            Order::Ship(ship) => self.shipping = ship,
            Order::Pay(pay) => self.pay = pay,
        }
    }
}

#[test]
fn radios_and_segments_pick_like_a_select() {
    let checkout = Checkout {
        shipping: 0,
        pay: "card",
        sent: None,
    };
    let mut ui = Harness::build(checkout, (320.0, 300.0), |_| {});
    ui.run("choose ship Express\nexpect ship selected=\"Express\"")
        .unwrap();
    assert_eq!(ui.screen().shipping, 1);
    ui.run("choose pay Cash").unwrap();
    assert_eq!(ui.screen().pay, "cash");
    let error = ui.run("choose ship Drone").unwrap_err();
    assert!(error.to_string().contains("no option \"Drone\""), "{error}");
    let error = ui.run("choose sending Card").unwrap_err();
    assert!(error.to_string().contains("not a select"), "{error}");
}

#[test]
fn progress_is_heard_and_a_spinner_comes_and_goes() {
    let checkout = Checkout {
        shipping: 0,
        pay: "card",
        sent: None,
    };
    let mut ui = Harness::build(checkout, (320.0, 300.0), |_| {});
    ui.frame();
    assert!(rndr_kit::entity::<Checkout>(ui.app().world(), "wait").is_some());
    rndr_kit::update::<Checkout, _>(ui.app().world_mut(), |c| c.sent = Some(0.25));
    ui.wait(400);
    let world = ui.app().world();
    let bar = rndr_kit::entity::<Checkout>(world, "sending").unwrap();
    let rect = *world.get::<rndr_core::Rect>(bar).unwrap();
    assert_eq!(rect.w, 320.0, "a bar fills the column");
    let access = world.get::<rndr_core::NumericAccess>(bar).map(|v| v.value);
    assert_eq!(access, Some(0.25), "the fraction is heard");
    assert!(rndr_kit::entity::<Checkout>(world, "wait").is_none());
    assert!(rndr_kit::problems::<Checkout>(world).is_empty());
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Profile,
    Notes,
    About,
}

struct Account {
    page: Page,
    bio: String,
    shows: usize,
    beta: bool,
}

#[derive(Clone)]
enum Acc {
    Show(Page),
    Bio(String),
}

impl UiConsumer for Account {
    type Action = Acc;

    #[view]
    fn view(&self) -> View<Acc> {
        Column {
            height: Fill,
            tabs: Tabs {
                label: "Account",
                selected: self.page,
                on_select: Show,
                profile: Tab {
                    label: "Profile",
                    value: Page::Profile,
                    padding: 8,
                    name: Text("Ada"),
                },
                notes: Tab {
                    label: "Notes",
                    value: Page::Notes,
                    bio: TextArea("Bio", value = &self.bio, min_lines = 2, on_change = Bio),
                },
                about: if self.beta {
                    Tab {
                        label: "About",
                        value: Page::About,
                        version: Text("Beta"),
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Acc, _: &mut Cx<Self>) {
        match action {
            Acc::Show(page) => {
                self.shows += 1;
                self.page = page;
            }
            Acc::Bio(bio) => self.bio = bio,
        }
    }
}

fn account() -> Harness<Account> {
    let account = Account {
        page: Page::Profile,
        bio: String::new(),
        shows: 0,
        beta: false,
    };
    let mut ui = Harness::build(account, (360.0, 300.0), |_| {});
    ui.frame();
    ui
}

#[test]
fn tabs_switch_by_press_or_by_label_and_keep_their_panels() {
    let mut ui = account();
    ui.run("press tabs/notes").unwrap();
    assert_eq!(ui.screen().page, Page::Notes);
    ui.run("choose tabs Profile").unwrap();
    assert_eq!(ui.screen().page, Page::Profile);
    assert_eq!(ui.screen().shows, 2);
    let _ = ui.run("press tabs/profile");
    assert_eq!(
        ui.screen().shows,
        2,
        "the tab already shown asks for nothing"
    );
    let error = ui.run("choose tabs About").unwrap_err();
    assert!(error.to_string().contains("no tab \"About\""), "{error}");
    rndr_kit::update::<Account, _>(ui.app().world_mut(), |a| a.beta = true);
    ui.run("choose tabs About").unwrap();
    assert_eq!(ui.screen().page, Page::About);
    let world = ui.app().world();
    assert!(rndr_kit::entity::<Account>(world, "tabs/about/version").is_some());
    assert!(rndr_kit::problems::<Account>(world).is_empty());
}

#[test]
fn a_text_area_takes_lines_and_follows_the_app() {
    let mut ui = account();
    ui.run(
        "press tabs/notes\ntype tabs/notes/bio \"Hello\"\nkey enter\ntype tabs/notes/bio \"there\"",
    )
    .unwrap();
    assert_eq!(ui.screen().bio, "Hello\nthere");
    rndr_kit::update::<Account, _>(ui.app().world_mut(), |a| a.bio = "Reset".into());
    ui.frame();
    ui.run("expect tabs/notes/bio value=\"Reset\"").unwrap();
    let world = ui.app().world();
    let field = rndr_kit::entity::<Account>(world, "tabs/notes/bio").unwrap();
    let rect = *world.get::<rndr_core::Rect>(field).unwrap();
    assert!(rect.h > 30.0, "two lines tall at least: {rect:?}");
}

#[test]
fn a_text_field_shows_its_edge_and_its_focus() {
    let mut ui = Harness::build(Notes::default(), (320.0, 240.0), |_| {});
    let chrome = |ui: &mut Harness<Notes>| {
        let world = ui.app().world();
        let field = rndr_kit::entity::<Notes>(world, "draft").unwrap();
        let border = *world.get::<rndr_core::Border>(field).unwrap();
        (border, world.get::<rndr_core::Color>(field).copied())
    };
    let (rest, fill) = chrome(&mut ui);
    assert_eq!(rest.width, 1.0);
    assert!(
        fill.is_some_and(|c| c.a > 0.0 && c.a < 0.2),
        "a faint fill: {fill:?}"
    );
    ui.run("type draft \"x\"").unwrap();
    let (focused, _) = chrome(&mut ui);
    assert_eq!(focused.width, 2.0, "the focus colour, thicker");
    assert_ne!(focused.color, rest.color);
}

struct Trash {
    items: Vec<&'static str>,
    asking: bool,
    deleted: Option<&'static str>,
    closes: usize,
}

#[derive(Clone)]
enum Bin {
    Ask,
    Cancel,
    Delete,
    Restore,
    Gone,
}

impl UiConsumer for Trash {
    type Action = Bin;

    #[view]
    fn view(&self) -> View<Bin> {
        Column {
            gap: 8,
            height: Fill,
            delete: Button("Delete first", on_press = Ask),
            ask: if self.asking {
                Dialog {
                    title: "Delete {self.items[0]}?",
                    on_close: Cancel,
                    why: Text("It goes for good."),
                    buttons: Row {
                        gap: 8,
                        cancel: Button("Cancel", on_press = Cancel),
                        confirm: Button("Delete", variant = Primary, on_press = Delete),
                    },
                }
            },
            toast: if let Some(item) = self.deleted {
                Toast(
                    "Deleted {item}",
                    undo = "Undo",
                    seconds = 3,
                    on_undo = Restore,
                    on_close = Gone,
                )
            },
        }
    }

    fn handle(&mut self, action: Bin, _: &mut Cx<Self>) {
        match action {
            Bin::Ask => self.asking = true,
            Bin::Cancel => self.asking = false,
            Bin::Delete => {
                self.asking = false;
                self.deleted = Some(self.items.remove(0));
            }
            Bin::Restore => self.items.insert(0, self.deleted.take().unwrap()),
            Bin::Gone => {
                self.closes += 1;
                self.deleted = None;
            }
        }
    }
}

fn trash() -> Harness<Trash> {
    let trash = Trash {
        items: vec!["a.txt", "b.txt"],
        asking: false,
        deleted: None,
        closes: 0,
    };
    Harness::build(trash, (360.0, 300.0), |_| {})
}

#[test]
fn a_dialog_opens_from_the_view_and_escape_closes_it() {
    let mut ui = trash();
    ui.run("press delete").unwrap();
    let world = ui.app().world();
    let dialog = rndr_kit::entity::<Trash>(world, "ask").unwrap();
    assert!(!world.has::<rndr_core::Hidden>(dialog), "open");
    let heading = rndr_kit::entity::<Trash>(world, "ask/title").unwrap();
    let text = world
        .get::<rndr_core::Label>(heading)
        .map(|l| l.text.clone());
    assert_eq!(
        text.as_deref(),
        Some("Delete a.txt?"),
        "the title is its heading"
    );
    ui.run("expect ask \"Delete a.txt?\"").unwrap();
    ui.run("key escape").unwrap();
    assert!(!ui.screen().asking, "escape sent on_close");
    let world = ui.app().world();
    assert!(!world.is_alive(dialog), "taken out of the view, it is gone");
    ui.run("press delete\npress ask/buttons/confirm").unwrap();
    assert_eq!(ui.screen().items, ["b.txt"]);
    assert!(rndr_kit::problems::<Trash>(ui.app().world()).is_empty());
}

struct Locked;

impl UiConsumer for Locked {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Column {
            ask: Dialog {
                title: "Must answer",
                ok: Button("OK"),
            },
        }
    }

    fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
}

#[test]
fn a_dialog_without_on_close_stays_while_the_view_has_it() {
    let mut ui = Harness::build(Locked, (300.0, 200.0), |_| {});
    ui.run("key escape").unwrap();
    ui.frame();
    let world = ui.app().world();
    let dialog = rndr_kit::entity::<Locked>(world, "ask").unwrap();
    assert!(!world.has::<rndr_core::Hidden>(dialog), "still open");
}

struct Print {
    copies: f64,
}

impl UiConsumer for Print {
    type Action = f64;

    #[view]
    fn view(&self) -> View<f64> {
        Column {
            copies: NumberField(
                "Copies",
                value = self.copies,
                min = 1,
                max = 20,
                on_change = |n| n,
            ),
        }
    }

    fn handle(&mut self, copies: f64, _: &mut Cx<Self>) {
        self.copies = copies;
    }
}

#[test]
fn a_number_field_steps_and_clamps() {
    let mut ui = Harness::build(Print { copies: 1.0 }, (300.0, 200.0), |_| {});
    ui.run("set copies 5").unwrap();
    assert_eq!(ui.screen().copies, 5.0);
    let field = rndr_kit::entity::<Print>(ui.app().world(), "copies").unwrap();
    rndr_core::request_focus(ui.app().world_mut(), field);
    ui.run("key up").unwrap();
    assert_eq!(ui.screen().copies, 6.0, "the arrow steps it");
    ui.run("set copies 50").unwrap();
    assert_eq!(ui.screen().copies, 20.0, "clamped");
    ui.run("expect copies value=20").unwrap();
}

struct Files {
    by_name: bool,
    archived: usize,
    deleted: usize,
    recent: Vec<&'static str>,
    opened: Option<&'static str>,
    locked: bool,
    tips: bool,
}

#[derive(Clone)]
enum File {
    Sort(bool),
    Archive,
    Delete,
    Open(&'static str),
    Tips,
}

impl UiConsumer for Files {
    type Action = File;

    #[view]
    fn view(&self) -> View<File> {
        Row {
            gap: 8,
            actions: Menu {
                label: "Actions",
                tooltip: "What to do with the file",
                heading: Text("Sort"),
                name: MenuItem("By name", checked = self.by_name, on_pick = Sort(true)),
                date: MenuItem("By date", checked = !self.by_name, on_pick = Sort(false)),
                line: Divider,
                recent: Menu {
                    label: "Open recent",
                    files: for file in &self.recent {
                        MenuItem(*file, key = *file, on_pick = Open(file))
                    },
                },
                archive: MenuItem("Archive", enabled = !self.locked, on_pick = Archive),
                delete: MenuItem("Delete", shortcut = "Del", danger = true, on_pick = Delete),
            },
            help: if self.tips {
                Button("Help", tooltip = "Open the guide", on_press = Tips)
            } else {
                Button("Help", on_press = Tips)
            },
        }
    }

    fn handle(&mut self, action: File, _: &mut Cx<Self>) {
        match action {
            File::Sort(by_name) => self.by_name = by_name,
            File::Archive => self.archived += 1,
            File::Delete => self.deleted += 1,
            File::Open(file) => self.opened = Some(file),
            File::Tips => self.tips = !self.tips,
        }
    }
}

fn files(locked: bool) -> Harness<Files> {
    let files = Files {
        by_name: true,
        archived: 0,
        deleted: 0,
        recent: vec!["a.txt", "b.txt"],
        opened: None,
        locked,
        tips: true,
    };
    Harness::build(files, (420.0, 320.0), |_| {})
}

#[test]
fn a_menu_opens_from_its_button_and_sends_what_is_picked() {
    let mut ui = files(false);
    ui.run("press actions/delete").unwrap();
    assert_eq!(ui.screen().deleted, 1);
    ui.run("press actions/date").unwrap();
    assert!(!ui.screen().by_name);
    ui.run("press actions/recent/files/b.txt").unwrap();
    assert_eq!(ui.screen().opened, Some("b.txt"), "through a submenu");

    ui.run("press actions/archive").unwrap();
    assert_eq!(ui.screen().archived, 1);

    let mut ui = files(true);
    let err = ui.run("press actions/archive").unwrap_err().to_string();
    assert!(err.contains("disabled"), "{err}");
    assert_eq!(ui.screen().archived, 0);
}

#[test]
fn a_tooltip_describes_its_button_until_the_view_drops_it() {
    fn tips(ui: &mut Harness<Files>) -> usize {
        let world = ui.app().world();
        world
            .entities_with::<rndr_core::Semantics>()
            .into_iter()
            .filter(|e| {
                world
                    .get::<rndr_core::Semantics>(*e)
                    .unwrap()
                    .name
                    .as_deref()
                    == Some("Open the guide")
            })
            .count()
    }
    let mut ui = files(false);
    assert_eq!(tips(&mut ui), 1, "the tooltip is in the accessibility tree");
    ui.run("press help").unwrap();
    assert_eq!(tips(&mut ui), 0, "and leaves with the prop");
    ui.run("press help").unwrap();
    assert_eq!(tips(&mut ui), 1);
    ui.run("expect help tooltip=\"Open the guide\"").unwrap();
}

struct Board {
    cards: Vec<u32>,
    log: Vec<String>,
    frozen: bool,
}

#[derive(Clone)]
enum Card {
    Open(u32),
    Remove(u32),
    Add,
    Freeze,
}

impl UiConsumer for Board {
    type Action = Card;

    #[view]
    fn view(&self) -> View<Card> {
        Column {
            gap: 8,
            padding: 16,
            height: Fill,
            cards: for id in &self.cards {
                Row {
                    key: *id,
                    padding: 8,
                    name: Text("Card {id}"),
                    open: Button("Open", on_press = Open(*id)),
                    menu: ContextMenu {
                        enabled: !self.frozen,
                        open: MenuItem("Open", on_pick = Open(*id)),
                        remove: MenuItem("Remove", danger = true, on_pick = Remove(*id)),
                    },
                }
            },
            freeze: Button("Freeze", on_press = Freeze),
            menu: if !self.cards.is_empty() {
                ContextMenu {
                    add: MenuItem("Add a card", on_pick = Add),
                }
            },
        }
    }

    fn handle(&mut self, action: Card, _: &mut Cx<Self>) {
        let line = match action {
            Card::Open(id) => format!("open {id}"),
            Card::Remove(id) => {
                self.cards.retain(|c| *c != id);
                format!("remove {id}")
            }
            Card::Add => {
                let next = self.cards.iter().max().map_or(1, |m| m + 1);
                self.cards.push(next);
                format!("add {next}")
            }
            Card::Freeze => {
                self.frozen = !self.frozen;
                "freeze".into()
            }
        };
        self.log.push(line);
    }
}

fn board() -> Harness<Board> {
    let board = Board {
        cards: vec![1, 2],
        log: Vec::new(),
        frozen: false,
    };
    Harness::build(board, (360.0, 300.0), |_| {})
}

#[test]
fn a_context_menu_opens_on_its_container_and_the_nearest_wins() {
    let mut ui = board();
    ui.run("press cards/2/menu/remove").unwrap();
    assert_eq!(
        ui.screen().log,
        ["remove 2"],
        "only what was picked, not a release"
    );
    ui.run("press menu/add").unwrap();
    assert_eq!(ui.screen().log, ["remove 2", "add 2"]);

    // A disabled one lets the one around it answer.
    ui.run("press freeze").unwrap();
    let row = rndr_kit::entity::<Board>(ui.app().world(), "cards/1").unwrap();
    assert!(!ui.app().world().has::<rndr_core::ContextTarget>(row));
    let err = ui.run("press cards/1/menu/open").unwrap_err().to_string();
    assert!(err.contains("disabled"), "{err}");
}

#[test]
fn shift_f10_opens_the_context_menu_around_focus() {
    let mut ui = board();
    let open = rndr_kit::entity::<Board>(ui.app().world(), "cards/1/open").unwrap();
    rndr_core::request_focus(ui.app().world_mut(), open);
    ui.run("key shift+f10").unwrap();
    let world = ui.app().world();
    let row = rndr_kit::entity::<Board>(world, "cards/1").unwrap();
    let menus: Vec<_> = world
        .entities_with::<rndr_core::AnchoredPopup>()
        .into_iter()
        .filter(|m| world.get::<rndr_core::AnchoredPopup>(*m).unwrap().anchor == row)
        .filter(|m| rndr_ui::menu::MenuHandle { root: *m }.is_open(world))
        .collect();
    assert_eq!(menus.len(), 1, "the row's menu, not the board's");
}

#[test]
fn a_container_stops_answering_when_its_context_menu_goes() {
    let mut ui = board();
    let root = rndr_kit::entity::<Board>(ui.app().world(), "").unwrap();
    assert!(ui.app().world().has::<rndr_core::ContextTarget>(root));
    ui.run("press cards/1/menu/remove").unwrap();
    ui.run("press cards/2/menu/remove").unwrap();
    assert!(ui.screen().cards.is_empty());
    assert!(!ui.app().world().has::<rndr_core::ContextTarget>(root));
}

struct Editor {
    saved: usize,
    searched: usize,
    wrapped: bool,
    dirty: bool,
    searching: bool,
    log: Vec<&'static str>,
}

#[derive(Clone)]
enum Ed {
    Save,
    Search,
    Wrap,
    Dirty,
}

impl UiConsumer for Editor {
    type Action = Ed;

    #[view]
    fn view(&self) -> View<Ed> {
        Column {
            bar: Row {
                save: Button(
                    "Save",
                    keys = "Mod+S",
                    enabled = self.dirty,
                    on_press = Save,
                ),
                view: Menu {
                    label: "View",
                    wrap: MenuItem(
                        "Wrap lines",
                        keys = "Alt+Z",
                        checked = self.wrapped,
                        on_pick = Wrap,
                    ),
                },
                edit: Button("Edit", on_press = Dirty),
            },
            search: if self.searching {
                Shortcut("Mod+K Mod+F", on_press = Search)
            },
            twice: Shortcut("Mod+S", on_press = Search),
            typing: Shortcut("k", on_press = Search),
        }
    }

    fn handle(&mut self, action: Ed, _: &mut Cx<Self>) {
        match action {
            Ed::Save => {
                self.saved += 1;
                self.dirty = false;
                self.log.push("save");
            }
            Ed::Search => {
                self.searched += 1;
                self.log.push("search");
            }
            Ed::Wrap => self.wrapped = !self.wrapped,
            Ed::Dirty => self.dirty = true,
        }
    }
}

fn editor(searching: bool) -> Harness<Editor> {
    let editor = Editor {
        saved: 0,
        searched: 0,
        wrapped: false,
        dirty: false,
        searching,
        log: Vec::new(),
    };
    Harness::build(editor, (420.0, 240.0), |_| {})
}

#[test]
fn keys_press_what_they_are_on_while_it_is_enabled() {
    let mut ui = editor(false);
    ui.run("key mod+s").unwrap();
    assert_eq!(
        ui.screen().saved,
        0,
        "Save is disabled while nothing changed"
    );
    assert_eq!(
        ui.screen().log,
        ["search"],
        "so the other Mod+S has the keys"
    );
    ui.run("press bar/edit").unwrap();
    let tree = ui.tree();
    assert!(
        tree.contains("! twice: IdentityConflict"),
        "both are enabled now: {tree}"
    );
    ui.run("key mod+s").unwrap();
    assert_eq!(
        ui.screen().saved,
        1,
        "the first enabled one in the view wins"
    );
    assert_eq!(ui.screen().log, ["search", "save"]);

    ui.run("key alt+z").unwrap();
    assert!(
        ui.screen().wrapped,
        "a menu item's keys pick it with the menu closed"
    );

    let tree = ui.tree();
    assert!(
        !tree.contains("IdentityConflict"),
        "Save is disabled again: {tree}"
    );
    assert!(
        tree.contains("! typing: InvalidProps"),
        "a bare letter: {tree}"
    );
}

#[test]
fn a_menu_item_shows_its_keys_as_the_platform_writes_them() {
    let mut ui = editor(false);
    ui.run("press bar/view").unwrap();
    let world = ui.app().world();
    let shown: Vec<String> = world
        .entities_with::<rndr_core::Label>()
        .into_iter()
        .map(|e| world.get::<rndr_core::Label>(e).unwrap().text.clone())
        .collect();
    let expected = if rndr_core::platform_of(world).primary_is_super() {
        "⌥Z"
    } else {
        "Alt+Z"
    };
    assert!(shown.iter().any(|t| t == expected), "{shown:?}");
}

#[test]
fn a_chord_fires_and_a_shortcut_leaves_with_the_view() {
    let mut ui = editor(true);
    ui.run("key mod+k\nkey mod+f").unwrap();
    assert_eq!(ui.screen().searched, 1);
    let view = ui.screen().view();
    assert!(matches!(view.shortcut("Mod+K Mod+F"), Some(Ed::Search)));
    assert!(
        matches!(view.shortcut("Mod+S"), Some(Ed::Search)),
        "Save is disabled, so the other Mod+S answers"
    );

    let mut ui = editor(false);
    ui.run("key mod+k\nkey mod+f").unwrap();
    assert_eq!(ui.screen().searched, 0);
}

struct Rows {
    opened: usize,
}

impl UiConsumer for Rows {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Column {
            height: Fill,
            list: List {
                label: "Rows",
                row_height: 40,
                rows: for id in 0..3u32 {
                    Row {
                        key: id,
                        open: Button("Open", keys = "Mod+O", on_press = ()),
                    }
                },
            },
        }
    }

    fn handle(&mut self, _: (), _: &mut Cx<Self>) {
        self.opened += 1;
    }
}

#[test]
fn keys_in_a_list_row_are_a_problem_and_not_bound() {
    let mut ui = Harness::build(Rows { opened: 0 }, (300.0, 200.0), |_| {});
    ui.run("key mod+o").unwrap();
    assert_eq!(ui.screen().opened, 0);
    let tree = ui.tree();
    assert!(tree.contains("! list/rows/0/open: InvalidProps"), "{tree}");
}

#[test]
fn a_toast_sits_at_the_foot_and_undo_sends_undo_then_close() {
    let mut ui = trash();
    ui.run("press delete\npress ask/buttons/confirm").unwrap();
    ui.run("expect toast \"Deleted a.txt\"").unwrap();
    let world = ui.app().world();
    let toast = rndr_kit::entity::<Trash>(world, "toast").unwrap();
    let rect = *world.get::<rndr_core::Rect>(toast).unwrap();
    assert!(
        rect.y + rect.h > 250.0 && rect.y + rect.h <= 300.0,
        "at the foot: {rect:?}"
    );

    ui.run("press toast/undo").unwrap();
    assert_eq!(ui.screen().items, ["a.txt", "b.txt"]);
    assert_eq!(ui.screen().closes, 1, "undo, then close");
    ui.run("gone toast").unwrap();
}

#[test]
fn a_toast_says_when_it_goes_by_itself() {
    let mut ui = trash();
    ui.run("press delete\npress ask/buttons/confirm").unwrap();
    ui.run("wait 1000").unwrap();
    assert_eq!(ui.screen().closes, 0);
    ui.run("wait 2500").unwrap();
    assert_eq!(ui.screen().closes, 1, "after three seconds");
    assert_eq!(ui.screen().items, ["b.txt"]);

    let mut ui = trash();
    ui.run("press delete\npress ask/buttons/confirm\npress toast/dismiss")
        .unwrap();
    assert_eq!(ui.screen().closes, 1);
}

#[derive(Default)]
struct Finder {
    query: String,
    hits: Vec<String>,
    runs: usize,
    found: Vec<String>,
}

#[derive(Clone)]
enum Find {
    Typed(String),
    Run,
    Found(String),
    Stop,
    Boom,
}

impl UiConsumer for Finder {
    type Action = Find;

    #[view]
    fn view(&self) -> View<Find> {
        let hits = self.hits.len();
        Column {
            query: TextField("Search", value = &self.query, on_change = Typed),
            status: Text("{hits} hits"),
            stop: Button("Stop", on_press = Stop),
            boom: Button("Boom", on_press = Boom),
        }
    }

    fn handle(&mut self, action: Find, cx: &mut Cx<Self>) {
        match action {
            Find::Typed(text) => {
                self.query = text;
                cx.after(Duration::from_millis(300), Find::Run)
                    .key("search");
            }
            Find::Run => {
                self.runs += 1;
                let query = self.query.clone();
                // A short query is slow, so a later one overtakes it.
                let ms = if query.len() < 3 { 900 } else { 100 };
                cx.spawn(async move {
                    rndr_core::sleep(Duration::from_millis(ms)).await;
                    Find::Found(query)
                })
                .key("search");
            }
            Find::Found(query) => {
                self.hits = query.chars().map(String::from).collect();
                self.found.push(query);
            }
            Find::Stop => cx.cancel("search"),
            Find::Boom => {
                cx.spawn(async {
                    if true {
                        panic!("a task that panics sends nothing");
                    }
                    Find::Stop
                });
            }
        }
    }
}

#[test]
fn a_delay_with_a_key_starts_over_when_asked_again() {
    let mut ui = Harness::new(Finder::default());
    ui.run("type query a\nwait 100\ntype query b\nwait 100\ntype query c")
        .unwrap();
    assert_eq!(ui.screen().runs, 0, "still typing");
    assert_eq!(ui.pending(), 1, "one delay, replaced twice");
    ui.run("settle\nexpect status \"3 hits\"").unwrap();
    assert_eq!(ui.screen().runs, 1);
    assert_eq!(ui.screen().found, ["abc"]);
}

#[test]
fn a_newer_task_with_the_same_key_drops_the_older_ones_result() {
    let mut ui = Harness::new(Finder::default());
    // "ab" searches for 900 ms; "abc" starts 400 ms in and takes 100 ms.
    ui.run("type query ab\nwait 400\ntype query c").unwrap();
    assert_eq!(ui.screen().runs, 1);
    ui.run("settle").unwrap();
    ui.wait(1500);
    assert_eq!(ui.screen().runs, 2);
    assert_eq!(ui.screen().found, ["abc"], "the slow reply never arrives");
}

#[test]
fn cancel_drops_a_keyed_ask_and_a_panic_sends_nothing() {
    let mut ui = Harness::new(Finder::default());
    ui.run("type query xyz\npress stop").unwrap();
    assert_eq!(ui.pending(), 0);
    ui.wait(2000);
    assert_eq!((ui.screen().runs, ui.screen().found.len()), (0, 0));

    ui.run("press boom").unwrap();
    ui.run("settle").unwrap();
    assert!(ui.screen().found.is_empty());
}

#[test]
fn handle_can_be_called_in_a_test_without_a_window() {
    let mut finder = Finder::default();
    let mut cx = Cx::new();
    finder.handle(Find::Typed("ab".into()), &mut cx);
    assert_eq!(finder.query, "ab");
    assert_eq!(cx.len(), 1, "asked for the delay");
}

#[test]
fn mounting_the_screen_again_cancels_what_it_asked_for() {
    let mut ui = Harness::new(Finder::default());
    ui.run("type query abc\nwait 400").unwrap();
    assert_eq!(ui.pending(), 1, "the search is running");
    let world = ui.app().world();
    let status = rndr_kit::entity::<Finder>(world, "status").unwrap();
    let column = world.get::<rndr_core::Parent>(status).unwrap().entity;
    let root = world.get::<rndr_core::Parent>(column).unwrap().entity;
    rndr_kit::mount(ui.app(), root, Finder::default());
    assert_eq!(ui.pending(), 0);
    ui.wait(1000);
    assert!(ui.screen().found.is_empty(), "the old search never lands");
}

struct Loader {
    items: Option<usize>,
}

impl UiConsumer for Loader {
    type Action = usize;

    #[view]
    fn view(&self) -> View<usize> {
        Column {
            state: match self.items {
                Some(n) => Text("{n} items"),
                None => Spinner("Loading"),
            },
        }
    }

    fn start(&mut self, cx: &mut Cx<Self>) {
        cx.spawn(async {
            rndr_core::sleep(Duration::from_millis(250)).await;
            3
        });
    }

    fn handle(&mut self, items: usize, _: &mut Cx<Self>) {
        self.items = Some(items);
    }
}

#[test]
fn start_asks_once_when_the_screen_is_mounted() {
    let mut ui = Harness::new(Loader { items: None });
    assert_eq!(ui.pending(), 1);
    assert!(ui.tree().contains("Spinner"), "{}", ui.tree());
    ui.run("settle\nexpect state \"3 items\"").unwrap();
    ui.wait(1000);
    assert_eq!(ui.pending(), 0, "start ran once");
}

#[derive(Default)]
struct Jot {
    draft: String,
    notes: Vec<String>,
    renaming: bool,
}

#[derive(Clone)]
enum Note {
    Draft(String),
    Add,
    Copy(usize),
    Paste,
    Pasted(String),
    Rename,
    Lost,
    Text,
    Done,
    Both,
}

impl UiConsumer for Jot {
    type Action = Note;

    #[view]
    fn view(&self) -> View<Note> {
        Column {
            title: Text("Jot"),
            draft: TextField("Note", value = &self.draft, on_change = Draft),
            tools: Row {
                add: Button("Add", on_press = Add),
                paste: Button("Paste", on_press = Paste),
                rename: Button("Rename", on_press = Rename),
                lost: Button("Lost", on_press = Lost),
                text: Button("Text", on_press = Text),
                done: Button("Done", on_press = Done),
                both: Button("Both", on_press = Both),
            },
            name: if self.renaming {
                TextField("Name", value = "", on_change = Draft)
            },
            notes: for (i, note) in self.notes.iter().enumerate() {
                Row {
                    key: i,
                    text: Text(note),
                    copy: Button("Copy", on_press = Copy(i)),
                }
            },
        }
    }

    fn start(&mut self, cx: &mut Cx<Self>) {
        cx.focus("draft");
    }

    fn handle(&mut self, action: Note, cx: &mut Cx<Self>) {
        match action {
            Note::Draft(text) => self.draft = text,
            Note::Add => {
                self.notes.push(std::mem::take(&mut self.draft));
                cx.focus("draft");
            }
            Note::Copy(i) => cx.copy(self.notes[i].clone()),
            Note::Paste => cx.paste(Note::Pasted),
            Note::Pasted(text) => self.draft.push_str(&text),
            Note::Rename => {
                self.renaming = true;
                cx.focus("name");
            }
            Note::Lost => cx.focus("nowhere"),
            Note::Text => cx.focus("title"),
            Note::Done => cx.unfocus(),
            Note::Both => {
                cx.focus("draft");
                cx.unfocus();
            }
        }
    }
}

#[test]
fn focus_goes_where_handle_asks_once_the_view_is_on_screen() {
    let mut ui = Harness::new(Jot::default());
    ui.run("expect focus draft").unwrap();
    ui.run("type draft milk\npress tools/add\nexpect focus draft")
        .unwrap();
    assert_eq!(ui.screen().notes, ["milk"]);
    // `name` only exists in the view this same handle produces.
    ui.run("press tools/rename\nexpect focus name").unwrap();
}

#[test]
fn focus_on_nothing_or_on_text_is_a_problem() {
    let mut ui = Harness::new(Jot::default());
    ui.run("press tools/lost").unwrap();
    assert!(ui.tree().contains("! nowhere: Stale"), "{}", ui.tree());
    ui.run("press tools/text").unwrap();
    assert!(ui.tree().contains("! title: InvalidProps"), "{}", ui.tree());
    assert_eq!(
        ui.focused().as_deref(),
        Some("tools/text"),
        "focus stays put"
    );
}

#[test]
fn copy_writes_the_clipboard_and_paste_reads_it_on_the_next_frame() {
    let mut ui = Harness::new(Jot::default());
    ui.run("type draft milk\npress tools/add\npress notes/0/copy")
        .unwrap();
    ui.run("expect clipboard milk").unwrap();
    let world = ui.app().world();
    assert!(
        world.resource::<rndr_core::Clipboard>().unwrap().dirty,
        "for the runner to push"
    );

    ui.run("clipboard \" and eggs\"\npress tools/paste")
        .unwrap();
    ui.frame();
    assert_eq!(ui.screen().draft, " and eggs");
    assert_eq!(ui.pending(), 0);
}

#[derive(Default)]
struct Tail {
    lines: Vec<String>,
    done: usize,
}

#[derive(Clone)]
enum Feed {
    Three,
    Burst,
    Slow(&'static str),
    Crash,
    Line(String),
    Done,
}

impl UiConsumer for Tail {
    type Action = Feed;

    #[view]
    fn view(&self) -> View<Feed> {
        let count = self.lines.len();
        Column {
            count: Text("{count} lines"),
            three: Button("Three", on_press = Three),
            burst: Button("Burst", on_press = Burst),
            a: Button("A", on_press = Slow("a")),
            b: Button("B", on_press = Slow("b")),
            crash: Button("Crash", on_press = Crash),
        }
    }

    fn handle(&mut self, action: Feed, cx: &mut Cx<Self>) {
        match action {
            Feed::Three => {
                cx.stream(|tx| async move {
                    for n in 1..=3 {
                        tx.send(Feed::Line(n.to_string())).await.unwrap();
                        rndr_core::sleep(Duration::from_millis(50)).await;
                    }
                    tx.send(Feed::Done).await.unwrap();
                });
            }
            Feed::Burst => {
                cx.stream(|tx| async move {
                    for n in 0..500 {
                        tx.send(Feed::Line(n.to_string())).await.unwrap();
                    }
                });
            }
            Feed::Slow(name) => {
                cx.stream(move |tx| async move {
                    for n in 0.. {
                        let line = format!("{name}{n}");
                        if tx.send(Feed::Line(line)).await.is_err() {
                            return;
                        }
                        rndr_core::sleep(Duration::from_millis(100)).await;
                    }
                })
                .key("slow");
            }
            Feed::Crash => {
                cx.stream(|tx| async move {
                    tx.send(Feed::Line("before".into())).await.unwrap();
                    rndr_core::sleep(Duration::from_millis(50)).await;
                    panic!("a stream that panics just ends");
                });
            }
            Feed::Line(line) => self.lines.push(line),
            Feed::Done => self.done += 1,
        }
    }
}

#[test]
fn a_stream_sends_in_order_and_ends_when_its_work_returns() {
    let mut ui = Harness::new(Tail::default());
    ui.run("press three").unwrap();
    assert_eq!(ui.pending(), 1);
    ui.run("settle\nexpect count \"3 lines\"").unwrap();
    assert_eq!(ui.screen().lines, ["1", "2", "3"]);
    assert_eq!(ui.screen().done, 1);
    assert_eq!(ui.pending(), 0);
}

#[test]
fn a_burst_bigger_than_the_queue_waits_for_the_ui_and_loses_nothing() {
    let mut ui = Harness::new(Tail::default());
    ui.run("press burst\nsettle").unwrap();
    let want: Vec<String> = (0..500).map(|n| n.to_string()).collect();
    assert_eq!(ui.screen().lines, want);
}

#[test]
fn a_stream_with_a_key_stops_when_the_next_one_starts() {
    let mut ui = Harness::new(Tail::default());
    ui.run("press a\nwait 250\npress b\nwait 250").unwrap();
    assert_eq!(ui.pending(), 1, "only b runs");
    let lines = &ui.screen().lines;
    let first_b = lines.iter().position(|l| l.starts_with('b')).unwrap();
    assert!(first_b >= 2, "a ran for a while: {lines:?}");
    assert!(
        lines[first_b..].iter().all(|l| l.starts_with('b')),
        "nothing from a after b started: {lines:?}"
    );
}

#[test]
fn a_stream_that_panics_ends_and_keeps_what_it_sent() {
    let mut ui = Harness::new(Tail::default());
    ui.run("press crash\nsettle").unwrap();
    assert_eq!(ui.screen().lines, ["before"]);
    assert_eq!(ui.pending(), 0);
}

#[test]
fn unfocus_leaves_nothing_focused_and_the_last_ask_wins() {
    let mut ui = Harness::new(Jot::default());
    ui.run("expect focus draft\npress tools/done").unwrap();
    assert_eq!(ui.focused(), None);
    ui.run("press tools/rename\nexpect focus name").unwrap();

    ui.run("press tools/both").unwrap();
    assert_eq!(ui.focused(), None, "unfocus came last");
}

#[derive(Clone, Debug, PartialEq)]
enum Route {
    Inbox,
    Message(u32),
}

struct Mailbox {
    stack: Vec<Route>,
    query: String,
}

impl Default for Mailbox {
    fn default() -> Self {
        Self {
            stack: vec![Route::Inbox],
            query: String::new(),
        }
    }
}

#[derive(Clone)]
enum Go {
    Open(u32),
    Back,
    Query(String),
}

impl UiConsumer for Mailbox {
    type Action = Go;

    #[view]
    fn view(&self) -> View<Go> {
        Pages {
            on_back: Back,
            pages: for route in &self.stack {
                match route {
                    Route::Inbox => Page {
                        key: "inbox",
                        title: "Inbox",
                        search: TextField("Search", value = &self.query, on_change = Query),
                        open: Button("Open 7", on_press = Open(7)),
                    },
                    Route::Message(id) => Page {
                        key: format!("message-{id}"),
                        title: "Message {id}",
                        reply: Button("Reply"),
                        next: Button("Open {id + 1}", on_press = Open(*id + 1)),
                    },
                }
            },
        }
    }

    fn handle(&mut self, action: Go, _: &mut Cx<Self>) {
        match action {
            Go::Open(id) => self.stack.push(Route::Message(id)),
            Go::Back => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
            }
            Go::Query(q) => self.query = q,
        }
    }
}

#[test]
fn a_page_on_top_covers_the_ones_under_it() {
    let mut ui = Harness::new(Mailbox::default());
    ui.run("gone back\npress pages/inbox/open").unwrap();
    assert_eq!(ui.screen().stack, [Route::Inbox, Route::Message(7)]);
    ui.run("gone pages/inbox/open\nexpect pages/message-7/reply")
        .unwrap();
    let err = ui.press("pages/inbox/open").unwrap_err();
    assert!(err.contains("pages/inbox/open"), "{err}");

    let tree = ui.tree();
    assert!(tree.contains("[inbox] covered"), "{tree}");
    assert!(tree.contains("Pages back=\"Inbox\""), "{tree}");
}

#[test]
fn back_takes_the_page_away_and_the_one_under_is_as_it_was() {
    let mut ui = Harness::new(Mailbox::default());
    ui.run("type pages/inbox/search hello\nexpect focus pages/inbox/search")
        .unwrap();
    ui.run("press pages/inbox/open").unwrap();
    assert_eq!(ui.focused(), None, "a covered button lets go of focus");

    ui.run("press back").unwrap();
    assert_eq!(ui.screen().stack, [Route::Inbox]);
    // Its paths go at once, and focus is back on the button that opened it.
    ui.run("gone pages/message-7/reply\nexpect focus pages/inbox/open")
        .unwrap();
    ui.run("gone back").unwrap();
    assert_eq!(ui.screen().query, "hello");
}

#[test]
fn pages_slide_in_and_a_popped_one_slides_away_over_the_page_under() {
    use rndr_core::motion::{target, value, Prop};
    let mut ui = Harness::new(Mailbox::default());
    let inbox = rndr_kit::entity::<Mailbox>(ui.app().world(), "pages/inbox").unwrap();
    ui.run("press pages/inbox/open").unwrap();
    let message = rndr_kit::entity::<Mailbox>(ui.app().world(), "pages/message-7").unwrap();
    let world = ui.app().world();
    let x = value(world, message, Prop::X).unwrap();
    assert!(
        x > 0.0,
        "a pushed page comes in from the trailing edge: {x}"
    );
    assert_eq!(target(world, message, Prop::X), Some(0.0));
    ui.wait(600);

    let inbox_at = ui.app().world().get::<rndr_core::Rect>(inbox).copied();
    ui.run("press back").unwrap();
    let world = ui.app().world();
    assert!(world.is_alive(message), "still sliding away");
    assert!(world.has::<rndr_core::IgnorePointer>(message));
    assert!(
        target(world, message, Prop::X).unwrap() > 0.0,
        "towards the trailing edge"
    );
    assert_eq!(target(world, message, Prop::Opacity), Some(0.0));
    // The page under is back in place at once, coming forward.
    assert_eq!(world.get::<rndr_core::Rect>(inbox).copied(), inbox_at);
    assert!(value(world, inbox, Prop::X).unwrap() < 0.0);
    ui.wait(600);
    assert!(
        !ui.app().world().is_alive(message),
        "gone once it has slid away"
    );
    assert_eq!(value(ui.app().world(), inbox, Prop::X), Some(0.0));
}

#[test]
fn the_back_keys_go_back_only_when_there_is_somewhere_to_go() {
    let keys = if cfg!(target_os = "macos") {
        "Cmd+["
    } else {
        "Alt+Left"
    };
    let mut ui = Harness::new(Mailbox::default());
    // Nothing to go back to, and the key isn't kept for later.
    ui.key(keys).unwrap();
    assert_eq!(ui.screen().stack, [Route::Inbox]);
    ui.run("press pages/inbox/open\npress pages/message-7/next")
        .unwrap();
    assert_eq!(ui.screen().stack.len(), 3);
    assert!(ui.screen().view().shortcut(keys).is_some());
    ui.key(keys).unwrap();
    assert_eq!(ui.screen().stack, [Route::Inbox, Route::Message(7)]);
    ui.run("expect pages/message-7/next").unwrap();
}

#[derive(Default)]
struct SignUp {
    name: String,
    email: String,
    agreed: bool,
    tried: bool,
    joined: bool,
}

#[derive(Clone)]
enum Join {
    Name(String),
    Email(String),
    Agree(bool),
    Submit,
}

impl SignUp {
    fn name_error(&self) -> Option<&'static str> {
        (self.tried && self.name.trim().is_empty()).then_some("Enter your name")
    }
    fn email_error(&self) -> Option<&'static str> {
        (self.tried && !self.email.contains('@')).then_some("Enter an email address")
    }
    fn terms_error(&self) -> Option<&'static str> {
        (self.tried && !self.agreed).then_some("Agree to the terms to join")
    }
}

impl UiConsumer for SignUp {
    type Action = Join;

    #[view]
    fn view(&self) -> View<Join> {
        Form {
            gap: 8,
            submit: "Join",
            on_submit: Submit,
            name: TextField(
                "Name",
                value = &self.name,
                error = self.name_error(),
                on_change = Name,
            ),
            email: TextField(
                "Email",
                value = &self.email,
                help = "We send one message a month",
                error = self.email_error(),
                on_change = Email,
            ),
            terms: Checkbox(
                "I agree to the terms",
                checked = self.agreed,
                error = self.terms_error(),
                on_change = Agree,
            ),
        }
    }

    fn handle(&mut self, action: Join, _: &mut Cx<Self>) {
        match action {
            Join::Name(name) => self.name = name,
            Join::Email(email) => self.email = email,
            Join::Agree(agreed) => self.agreed = agreed,
            Join::Submit => {
                self.tried = true;
                self.joined = self.name_error().is_none()
                    && self.email_error().is_none()
                    && self.terms_error().is_none();
            }
        }
    }
}

/// What assistive tech is told about the control at `path`.
fn access(ui: &mut Harness<SignUp>, path: &str) -> rndr_core::AccessDetails {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<SignUp>(world, path).unwrap();
    rndr_core::access_details(world, entity)
}

#[test]
fn a_submit_with_errors_focuses_the_first_and_marks_each_invalid() {
    let mut ui = Harness::new(SignUp::default());
    let email = access(&mut ui, "email");
    assert_eq!(email.description, "We send one message a month");
    assert!(!email.invalid);

    ui.run("type email ada@example.com\npress submit").unwrap();
    assert!(!ui.screen().joined);
    ui.run("expect focus name").unwrap();
    let name = access(&mut ui, "name");
    assert_eq!(name.description, "Enter your name");
    assert!(name.invalid);
    assert!(!access(&mut ui, "email").invalid);
    let tree = ui.tree();
    assert!(tree.contains("error=\"Enter your name\""), "{tree}");

    // Fixing it clears the error once the app says so.
    ui.run("type name Ada\npress terms\npress submit").unwrap();
    assert!(ui.screen().joined);
    assert!(!access(&mut ui, "name").invalid);
}

#[test]
fn enter_in_a_field_submits_its_form() {
    let mut ui = Harness::new(SignUp::default());
    ui.run("type name Ada\ntype email nope\nkey enter").unwrap();
    assert!(ui.screen().tried);
    assert!(!ui.screen().joined);
    ui.run("expect focus email").unwrap();
    let email = access(&mut ui, "email");
    assert_eq!(email.description, "Enter an email address");
}

#[test]
fn a_check_box_says_what_is_wrong_and_takes_focus_when_it_is_first() {
    let mut ui = Harness::new(SignUp::default());
    assert_eq!(access(&mut ui, "terms").description, "");
    ui.run("type name Ada\ntype email ada@example.com\npress submit")
        .unwrap();
    assert!(!ui.screen().joined);
    ui.run("expect focus terms\nexpect terms Agree to the terms to join")
        .unwrap();
    let terms = access(&mut ui, "terms");
    assert_eq!(terms.description, "Agree to the terms to join");
    assert!(terms.invalid);
    let tree = ui.tree();
    assert!(
        tree.contains("error=\"Agree to the terms to join\""),
        "{tree}"
    );

    ui.run("key space\npress submit").unwrap();
    assert!(ui.screen().joined);
    assert!(!access(&mut ui, "terms").invalid);
}

/// A switch the app says is wrong while it is off.
#[derive(Default)]
struct Backups {
    on: bool,
    complain: bool,
}

#[derive(Clone)]
enum Backup {
    Set(bool),
}

impl UiConsumer for Backups {
    type Action = Backup;

    #[view]
    fn view(&self) -> View<Backup> {
        let error = (self.complain && !self.on).then_some("Backups are off");
        Column {
            backups: Switch(
                "Back up nightly",
                checked = self.on,
                error = error,
                on_change = Backup::Set,
            ),
        }
    }

    fn handle(&mut self, action: Backup, _: &mut Cx<Self>) {
        match action {
            Backup::Set(on) => {
                self.on = on;
                self.complain = true;
            }
        }
    }
}

#[test]
fn a_control_keeps_its_focus_as_its_error_comes_and_goes() {
    let mut ui = Harness::new(Backups::default());
    let before = rndr_kit::entity::<Backups>(ui.app().world(), "backups").unwrap();
    // On, then off: the error appears around the focused switch...
    ui.run("press backups\npress backups\nexpect focus backups\nexpect backups Backups are off")
        .unwrap();
    let world = ui.app().world();
    let switch = rndr_kit::entity::<Backups>(world, "backups").unwrap();
    assert_eq!(switch, before, "the switch was made again");
    let details = rndr_core::access_details(world, switch);
    assert!(details.invalid);
    assert_eq!(details.description, "Backups are off");

    // ...and goes, leaving it where it was.
    ui.run("press backups\nexpect focus backups").unwrap();
    assert!(ui.screen().on);
    let world = ui.app().world();
    let switch = rndr_kit::entity::<Backups>(world, "backups").unwrap();
    assert_eq!(switch, before, "the switch was made again");
    let details = rndr_core::access_details(world, switch);
    assert!(!details.invalid);
    assert_eq!(details.description, "");
    assert!(rndr_kit::problems::<Backups>(world).is_empty());
}

struct People {
    people: Vec<(u32, &'static str, u32)>,
    sort: rndr_kit::Sort,
    selected: Option<u32>,
    opened: Option<u32>,
}

impl Default for People {
    fn default() -> Self {
        Self {
            people: vec![(1, "Grace", 85), (2, "Ada", 36), (3, "Linus", 54)],
            sort: rndr_kit::Sort {
                column: "name",
                ascending: true,
            },
            selected: None,
            opened: None,
        }
    }
}

#[derive(Clone)]
enum Pick {
    Sort(rndr_kit::Sort),
    Select(u32),
    Open(u32),
}

impl UiConsumer for People {
    type Action = Pick;

    #[view]
    fn view(&self) -> View<Pick> {
        let mut people = self.people.clone();
        people.sort_by(|a, b| match self.sort.column {
            "age" => a.2.cmp(&b.2),
            _ => a.1.cmp(b.1),
        });
        if !self.sort.ascending {
            people.reverse();
        }
        Table {
            label: "People",
            sort: Some(self.sort),
            selected: self.selected,
            on_sort: Pick::Sort,
            on_select: Select,
            on_activate: Open,
            name: TableColumn("Name", width = 160, sortable = true),
            age: TableColumn("Age", width = 80, align = End, sortable = true),
            rows: for (id, name, age) in people {
                Row {
                    key: id,
                    name: Text(name),
                    age: Text("{age}"),
                }
            },
        }
    }

    fn handle(&mut self, action: Pick, _: &mut Cx<Self>) {
        match action {
            Pick::Sort(sort) => self.sort = sort,
            Pick::Select(id) => self.selected = Some(id),
            Pick::Open(id) => self.opened = Some(id),
        }
    }
}

#[test]
fn a_table_header_asks_for_a_sort_and_the_app_orders_the_rows() {
    let mut ui = Harness::new(People::default());
    ui.run("expect rows/2/name Ada\nexpect rows/1/age 85")
        .unwrap();
    let ada = |ui: &mut Harness<People>| {
        let world = ui.app().world();
        let entity = rndr_kit::entity::<People>(world, "rows/2/name").unwrap();
        world.get::<rndr_core::Rect>(entity).map(|r| r.y)
    };
    let first = ada(&mut ui);

    ui.press("name").unwrap();
    assert_eq!(
        ui.screen().sort,
        rndr_kit::Sort {
            column: "name",
            ascending: false
        }
    );
    ui.wait(400);
    assert!(ada(&mut ui) > first, "Ada went from first to last");

    ui.press("age").unwrap();
    assert_eq!(
        ui.screen().sort,
        rndr_kit::Sort {
            column: "age",
            ascending: true
        }
    );
    assert!(rndr_kit::problems::<People>(ui.app().world()).is_empty());
}

#[test]
fn a_table_row_selects_and_activates_by_its_key() {
    let mut ui = Harness::new(People::default());
    ui.press("rows/3").unwrap();
    assert_eq!(ui.screen().selected, Some(3));
    ui.run("key enter").unwrap();
    assert_eq!(ui.screen().opened, Some(3));
}

/// Every kind of control, each with an error while `bad` is set.
struct Controls {
    bad: bool,
}

#[derive(Clone)]
enum Nothing {
    Flip,
    Changed,
}

impl UiConsumer for Controls {
    type Action = Nothing;

    #[view]
    fn view(&self) -> View<Nothing> {
        let e = self.bad.then_some("Needs fixing");
        let options = [(0, "One"), (1, "Two")];
        Column {
            flip: Button("Flip", on_press = Nothing::Flip),
            check: Checkbox(
                "Check",
                checked = false,
                error = e,
                on_change = |_| Nothing::Changed,
            ),
            switch: Switch(
                "Switch",
                checked = false,
                error = e,
                on_change = |_| Nothing::Changed,
            ),
            slider: Slider(
                "Slider",
                value = 30,
                error = e,
                on_change = |_| Nothing::Changed,
            ),
            number: NumberField(
                "Number",
                value = 3,
                error = e,
                on_change = |_| Nothing::Changed,
            ),
            select: Select(
                "Select",
                options = options,
                selected = None,
                error = e,
                on_change = |_| Nothing::Changed,
            ),
            radio: Radio(
                "Radio",
                options = options,
                selected = None,
                error = e,
                on_change = |_| Nothing::Changed,
            ),
            segmented: Segmented(
                "Segmented",
                options = options,
                selected = 0,
                error = e,
                on_change = |_| Nothing::Changed,
            ),
        }
    }

    fn handle(&mut self, action: Nothing, _: &mut Cx<Self>) {
        if let Nothing::Flip = action {
            self.bad = !self.bad;
        }
    }
}

/// Whether the danger stroke is drawn anywhere in what the control at
/// `path` is made of, as an edge or a fill, or on the frame it sits in (a
/// number field's path names its field, framed by the row around it).
fn edged_in_danger(ui: &mut Harness<Controls>, path: &str) -> bool {
    let world = ui.app().world();
    let danger = world
        .resource::<rndr_ui::UiTheme>()
        .cloned()
        .unwrap_or_default()
        .color(rndr_ui::Token::DangerStroke);
    let control = rndr_kit::entity::<Controls>(world, path).unwrap();
    let frame = world.get::<rndr_core::Parent>(control).map(|p| p.entity);
    if let Some(frame) = frame {
        if world.get::<rndr_core::Border>(frame).map(|b| b.color) == Some(danger) {
            return true;
        }
    }
    let mut stack = vec![control];
    while let Some(entity) = stack.pop() {
        let border = world.get::<rndr_core::Border>(entity).map(|b| b.color);
        let fill = world.get::<rndr_core::Color>(entity).copied();
        if border == Some(danger) || fill == Some(danger) {
            return true;
        }
        stack.extend(rndr_core::children_of(world, entity));
    }
    false
}

#[test]
fn every_control_with_an_error_is_edged_in_danger() {
    let controls = [
        "check",
        "switch",
        "slider",
        "number",
        "select",
        "radio",
        "segmented",
    ];
    let mut ui = Harness::new(Controls { bad: true });
    ui.frame();
    for path in controls {
        assert!(edged_in_danger(&mut ui, path), "{path} shows no error");
    }
    // The number field shows its note once, in its own message line.
    let world = ui.app().world();
    let field = rndr_kit::entity::<Controls>(world, "number").unwrap();
    let mut root = field;
    while let Some(parent) = world.get::<rndr_core::Parent>(root).map(|p| p.entity) {
        if rndr_kit::entity::<Controls>(world, "").is_some_and(|top| top == parent) {
            break;
        }
        root = parent;
    }
    let mut said = 0;
    let mut stack = vec![root];
    while let Some(entity) = stack.pop() {
        let text = world
            .get::<rndr_core::Label>(entity)
            .map(|l| l.text.as_str());
        let shown = !world.has::<rndr_core::Hidden>(entity);
        said += usize::from(shown && text == Some("Needs fixing"));
        stack.extend(rndr_core::children_of(world, entity));
    }
    assert_eq!(said, 1, "the number field's note shows {said} times");

    ui.run("press flip").unwrap();
    ui.frame();
    for path in controls {
        assert!(
            !edged_in_danger(&mut ui, path),
            "{path} still shows an error"
        );
    }
}

// ---- A window's frame: sidebar and split ------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Inbox,
    Folder(u32),
    Settings,
}

struct Frame {
    place: Place,
    folders: Vec<u32>,
    share: f64,
    picks: usize,
    resizes: Vec<f64>,
}

#[derive(Clone)]
enum Mb {
    Go(Place),
    Resize(f64),
}

impl UiConsumer for Frame {
    type Action = Mb;

    #[view]
    fn view(&self) -> View<Mb> {
        Row {
            height: Fill,
            nav: Sidebar {
                title: "Frame",
                selected: self.place,
                on_select: Go,
                inbox: SidebarItem("Inbox", value = Place::Inbox, icon = Mail),
                folders: SidebarSection {
                    title: "Folders",
                    list: for &id in &self.folders {
                        SidebarItem(
                            "Folder {id}",
                            key = id,
                            value = Place::Folder(id),
                            icon = Folder,
                        )
                    },
                },
                settings: SidebarItem(
                    "Settings",
                    value = Place::Settings,
                    icon = Settings,
                    pinned = true,
                ),
            },
            body: Split {
                ratio: self.share,
                min: 100,
                on_resize: Resize,
                list: Column {
                    padding: 8,
                    title: Text(format!("{:?}", self.place)),
                },
                detail: Column {
                    padding: 8,
                    hello: Text("Nothing open"),
                },
            },
        }
    }

    fn handle(&mut self, action: Mb, _: &mut Cx<Self>) {
        match action {
            Mb::Go(place) => {
                self.picks += 1;
                self.place = place;
            }
            Mb::Resize(share) => {
                self.resizes.push(share);
                self.share = share;
            }
        }
    }
}

fn frame() -> Harness<Frame> {
    let frame = Frame {
        place: Place::Inbox,
        folders: vec![1, 2],
        share: 0.4,
        picks: 0,
        resizes: Vec::new(),
    };
    let mut ui = Harness::build(frame, (720.0, 400.0), |_| {});
    ui.frame();
    ui.frame();
    ui
}

#[test]
fn a_sidebar_picks_by_press_or_label_and_follows_its_rows() {
    let mut ui = frame();
    assert!(rndr_kit::problems::<Frame>(ui.app().world()).is_empty());
    ui.run("press nav/folders/list/2\nexpect body/list/title \"Folder(2)\"")
        .unwrap();
    assert_eq!(ui.screen().place, Place::Folder(2));
    ui.run("choose nav Settings").unwrap();
    assert_eq!(ui.screen().place, Place::Settings);
    let _ = ui.run("press nav/settings");
    assert_eq!(ui.screen().picks, 2, "the selected row asks for nothing");
    let error = ui.run("choose nav Drafts").unwrap_err();
    assert!(error.to_string().contains("no row \"Drafts\""), "{error}");

    // A folder that arrives is a row that can be picked; one that goes is gone.
    rndr_kit::update::<Frame, _>(ui.app().world_mut(), |m| m.folders = vec![2, 3]);
    ui.frame();
    ui.run("press nav/folders/list/3").unwrap();
    assert_eq!(ui.screen().place, Place::Folder(3));
    let world = ui.app().world();
    assert!(rndr_kit::entity::<Frame>(world, "nav/folders/list/1").is_none());
    assert!(rndr_kit::problems::<Frame>(world).is_empty());

    // The sidebar keeps its width beside the split, which takes the rest.
    let mut rect = |path: &str| {
        let world = ui.app().world();
        let entity = rndr_kit::entity::<Frame>(world, path).unwrap();
        *world.get::<rndr_core::Rect>(entity).unwrap()
    };
    let (nav, list, detail) = (rect("nav"), rect("body/list"), rect("body/detail"));
    assert!((nav.w - 220.0).abs() < 1.0, "{nav:?}");
    assert!(list.x >= nav.x + nav.w - 1.0, "{list:?} after {nav:?}");
    assert!(detail.x > list.x + list.w, "{detail:?} after {list:?}");
    assert!(detail.x + detail.w <= 721.0, "{detail:?}");
}

#[test]
fn a_split_resizes_and_tells_the_app_only_what_moved() {
    let mut ui = frame();
    assert!(
        ui.screen().resizes.is_empty(),
        "the share the app gave is not sent back: {:?}",
        ui.screen().resizes
    );
    let width = |ui: &mut Harness<Frame>, path: &str| {
        let world = ui.app().world();
        let entity = rndr_kit::entity::<Frame>(world, path).unwrap();
        world.get::<rndr_core::Rect>(entity).unwrap().w
    };
    let before = width(&mut ui, "body/list");
    ui.run("set body 0.7").unwrap();
    ui.frame();
    let share = ui.screen().share;
    assert!((share - 0.7).abs() < 0.01, "{share}");
    assert!(width(&mut ui, "body/list") > before + 50.0, "the list grew");

    // The minimum holds: the app hears the share it can have.
    ui.run("set body 0.99").unwrap();
    ui.frame();
    let share = ui.screen().share;
    assert!(share < 0.99, "the detail keeps 100 points: {share}");
    assert!(width(&mut ui, "body/detail") >= 99.0);

    // A share from the app moves the sash and is not echoed.
    let heard = ui.screen().resizes.len();
    rndr_kit::update::<Frame, _>(ui.app().world_mut(), |m| m.share = 0.3);
    ui.frame();
    ui.frame();
    assert_eq!(ui.screen().resizes.len(), heard);
    assert!(width(&mut ui, "body/list") < before);
}

// ---- The menu bar ------------------------------------------------------------

#[derive(Default)]
struct Writer {
    news: usize,
    zoomed: bool,
    dirty: bool,
    no_bar: bool,
}

#[derive(Clone)]
enum Wr {
    New,
    Save,
    Zoom(bool),
}

impl UiConsumer for Writer {
    type Action = Wr;

    #[view]
    fn view(&self) -> View<Wr> {
        Column {
            height: Fill,
            menus: if !self.no_bar {
                MenuBar {
                    file: Menu {
                        label: "File",
                        new: MenuItem("New", keys = "Mod+N", on_pick = New),
                        save: MenuItem(
                            "Save",
                            keys = "Mod+S",
                            enabled = self.dirty,
                            on_pick = Save,
                        ),
                        recent: Menu {
                            label: "Recent",
                            a: MenuItem("a.txt", on_pick = New),
                        },
                    },
                    view: Menu {
                        label: "View",
                        heading: Text("Size"),
                        zoom: MenuItem("Zoom", checked = self.zoomed, on_pick = Zoom(!self.zoomed)),
                    },
                }
            },
            body: Text("{self.news} new"),
        }
    }

    fn handle(&mut self, action: Wr, _: &mut Cx<Self>) {
        match action {
            Wr::New => {
                self.news += 1;
                self.dirty = true;
            }
            Wr::Save => self.dirty = false,
            Wr::Zoom(zoomed) => self.zoomed = zoomed,
        }
    }
}

fn writer_on(platform: rndr_core::Platform) -> Harness<Writer> {
    let mut ui = Harness::build(Writer::default(), (480.0, 320.0), |world| {
        world.insert_resource(platform);
    });
    ui.frame();
    ui
}

#[test]
fn without_a_native_bar_the_menus_are_drawn_in_a_row() {
    let mut ui = writer_on(rndr_core::Platform::X11);
    ui.run("press menus/file/new\nkey mod+n\nexpect body \"2 new\"")
        .unwrap();
    ui.run("press menus/view/zoom").unwrap();
    assert!(ui.screen().zoomed);
    let world = ui.app().world();
    assert!(
        rndr_core::app_menu(world).is_none(),
        "nothing for the platform"
    );
    let rect = |path: &str| {
        let entity = rndr_kit::entity::<Writer>(world, path).unwrap();
        *world.get::<rndr_core::Rect>(entity).unwrap()
    };
    let (file, view, body) = (rect("menus/file"), rect("menus/view"), rect("body"));
    assert!(view.x > file.x + file.w - 1.0, "{view:?} beside {file:?}");
    assert!((view.y - file.y).abs() < 1.0);
    assert!(body.y >= file.y + file.h - 1.0, "the bar is above the body");
    assert!(rndr_kit::problems::<Writer>(world).is_empty());
}

#[test]
fn a_native_bar_goes_to_the_platform_and_sends_what_is_picked() {
    use rndr_core::tray::Entry;
    let mut ui = writer_on(rndr_core::Platform::Mac);
    let world = ui.app().world();
    assert!(rndr_kit::problems::<Writer>(world).is_empty());
    assert!(
        rndr_kit::entity::<Writer>(world, "menus/file").is_none(),
        "it takes no room in the window"
    );
    let menu = rndr_core::app_menu(world)
        .expect("a bar for the platform")
        .clone();
    let titles: Vec<&str> = menu
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Submenu(s) => Some(s.label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(titles, ["File", "View"]);
    let Entry::Submenu(file) = &menu.entries()[0] else {
        unreachable!()
    };
    let Entry::Item(new) = &file.menu.entries()[0] else {
        panic!("{file:?}")
    };
    assert_eq!(
        (new.label.as_str(), new.shortcut.as_str()),
        ("New", "Cmd+N")
    );
    let Entry::Item(save) = &file.menu.entries()[1] else {
        panic!("{file:?}")
    };
    assert!(!save.enabled, "nothing to save yet");

    // A pick from the platform, and the keys, which the kit binds too.
    ui.run("press menus/file/new\nkey mod+n\nexpect body \"2 new\"")
        .unwrap();
    let error = ui.run("press menus/file/nothing").unwrap_err();
    assert!(error.to_string().contains("nothing at"), "{error}");
    ui.run("press menus/file/save").unwrap();
    assert!(!ui.screen().dirty);
    let error = ui.run("press menus/file/save").unwrap_err();
    assert!(error.to_string().contains("disabled"), "{error}");
    ui.run("press menus/file/recent/a").unwrap();
    assert_eq!(ui.screen().news, 3);

    // A change in the view changes the platform's bar; one it already has does not.
    let _ = rndr_core::take_app_menu_change(ui.app().world_mut());
    ui.run("press menus/view/zoom").unwrap();
    let world = ui.app().world_mut();
    let menu = rndr_core::take_app_menu_change(world).expect("the check mark moved");
    let Entry::Submenu(view) = &menu.entries()[1] else {
        unreachable!()
    };
    assert!(matches!(&view.menu.entries()[1], Entry::Item(i) if i.checked));
    ui.frame();
    assert!(rndr_core::take_app_menu_change(ui.app().world_mut()).is_none());

    // A bar that leaves the view leaves the window.
    rndr_kit::update::<Writer, _>(ui.app().world_mut(), |e| e.no_bar = true);
    ui.frame();
    let world = ui.app().world();
    assert!(rndr_core::app_menu(world).unwrap().entries().is_empty());
    let news = ui.screen().news;
    let _ = ui.run("key mod+n");
    assert_eq!(ui.screen().news, news, "its keys went with it");
}

// ---- The command palette -----------------------------------------------------

struct Desk {
    picked: Vec<&'static str>,
    recent: Vec<String>,
    bar_in_palette: bool,
    palette: bool,
}

impl Default for Desk {
    fn default() -> Self {
        Self {
            picked: Vec::new(),
            recent: vec!["a.txt".into(), "b.txt".into()],
            bar_in_palette: true,
            palette: true,
        }
    }
}

#[derive(Clone)]
enum Dk {
    Did(&'static str),
    Open(usize),
}

impl UiConsumer for Desk {
    type Action = Dk;

    #[view]
    fn view(&self) -> View<Dk> {
        Column {
            menus: MenuBar {
                file: Menu {
                    label: "File",
                    new: MenuItem("New", keys = "Mod+N", on_pick = Did("new")),
                    save: MenuItem("Save", enabled = false, on_pick = Did("save")),
                },
                view: Menu {
                    label: "View",
                    zoom: MenuItem("Zoom", on_pick = Did("zoom")),
                },
            },
            palette: if self.palette {
                Palette {
                    menus: self.bar_in_palette,
                    theme: MenuItem("Toggle theme", keys = "Mod+Shift+T", on_pick = Did("theme")),
                    heading: Text("Recent"),
                    recent: for (i, file) in self.recent.iter().enumerate() {
                        MenuItem(file, key = i, on_pick = Open(i))
                    },
                }
            },
            name: TextField("Name"),
        }
    }

    fn handle(&mut self, action: Dk, _: &mut Cx<Self>) {
        let did = match action {
            Dk::Did(what) => what,
            Dk::Open(0) => "open a",
            Dk::Open(_) => "open b",
        };
        self.picked.push(did);
    }
}

fn desk_on(platform: rndr_core::Platform) -> Harness<Desk> {
    let mut ui = Harness::build(Desk::default(), (720.0, 560.0), |world| {
        world.insert_resource(platform);
    });
    ui.frame();
    ui
}

/// The open palette's popup, and every text in it.
fn palette_texts(world: &rndr_core::World) -> Option<Vec<String>> {
    let popup = world
        .entities_with::<rndr_core::AnchoredPopup>()
        .into_iter()
        .find(|e| !world.has::<rndr_core::Hidden>(*e) && has_field(world, *e))?;
    let mut texts = Vec::new();
    let mut stack = vec![popup];
    while let Some(entity) = stack.pop() {
        if world.has::<rndr_core::Hidden>(entity) {
            continue;
        }
        if let Some(label) = world.get::<rndr_core::Label>(entity) {
            texts.push(label.text.clone());
        }
        if let Some(children) = world.get::<rndr_core::Children>(entity) {
            stack.extend(children.list.iter().copied());
        }
    }
    Some(texts)
}

/// Whether a search field is in `entity`: a palette, not a menu.
fn has_field(world: &rndr_core::World, entity: rndr_core::Entity) -> bool {
    world.has::<rndr_core::TextField>(entity)
        || world
            .get::<rndr_core::Children>(entity)
            .is_some_and(|c| c.list.iter().any(|child| has_field(world, *child)))
}

fn focused(ui: &mut Harness<Desk>) -> Option<rndr_core::Entity> {
    ui.app()
        .world()
        .resource::<rndr_core::Focus>()
        .and_then(|f| f.entity)
}

#[test]
fn the_palette_lists_the_menus_and_its_own_commands_and_gives_focus_back() {
    let mut ui = desk_on(rndr_core::Platform::X11);
    assert!(rndr_kit::problems::<Desk>(ui.app().world()).is_empty());
    // With nothing focused, a pick leaves nothing focused.
    ui.run("key mod+k\ntype palette \"zoo\"\nkey enter")
        .unwrap();
    ui.frame();
    assert_eq!(focused(&mut ui), None);
    rndr_kit::update::<Desk, _>(ui.app().world_mut(), |d| d.picked.clear());
    ui.frame();
    let name = rndr_kit::entity::<Desk>(ui.app().world(), "name").unwrap();
    rndr_core::request_focus(ui.app().world_mut(), name);
    ui.frame();
    assert_eq!(focused(&mut ui), Some(name));
    assert!(
        palette_texts(ui.app().world()).is_none(),
        "closed until asked"
    );

    ui.run("key mod+k").unwrap();
    let texts = palette_texts(ui.app().world()).expect("open");
    for want in [
        "File",
        "New",
        "Ctrl+N",
        "Save",
        "View",
        "Zoom",
        "Toggle theme",
    ] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
    for want in ["Recent", "a.txt", "b.txt", "Ctrl+Shift+T"] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
    assert_ne!(focused(&mut ui), Some(name), "the search field has it");

    // Typing filters, Enter picks and closes, and focus goes back.
    ui.run("type palette \"zoo\"\nkey enter").unwrap();
    assert_eq!(ui.screen().picked, ["zoom"]);
    ui.frame();
    assert!(palette_texts(ui.app().world()).is_none());
    assert_eq!(focused(&mut ui), Some(name));

    // Escape closes it too, picking nothing.
    ui.run("key mod+k\nkey escape").unwrap();
    ui.frame();
    assert!(palette_texts(ui.app().world()).is_none());
    assert_eq!(focused(&mut ui), Some(name));
    assert_eq!(ui.screen().picked, ["zoom"]);

    // A disabled menu item is listed but can't be picked.
    ui.run("key mod+k\ntype palette \"save\"\nkey enter")
        .unwrap();
    assert_eq!(ui.screen().picked, ["zoom"]);
    ui.run("key escape").unwrap();

    // Its commands are paths, and its items' keys work without opening it.
    ui.run("press palette/recent/1\nkey mod+shift+t").unwrap();
    assert_eq!(ui.screen().picked, ["zoom", "open b", "theme"]);
    let error = ui.press("palette/nothing").unwrap_err();
    assert!(error.contains("nothing at"), "{error}");
}

#[test]
fn a_palette_can_leave_the_menus_out_and_leaves_with_the_view() {
    let mut ui = desk_on(rndr_core::Platform::Mac);
    rndr_kit::update::<Desk, _>(ui.app().world_mut(), |d| d.bar_in_palette = false);
    ui.frame();
    ui.press("palette").unwrap();
    let texts = palette_texts(ui.app().world()).expect("open");
    assert!(!texts.iter().any(|t| t == "Zoom"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Toggle theme"), "{texts:?}");
    assert!(
        texts.iter().any(|t| t == "⇧⌘T"),
        "macOS writes keys its way: {texts:?}"
    );

    // Nothing had focus before it opened, so nothing has it after.
    ui.run("key escape").unwrap();
    ui.frame();
    assert_eq!(focused(&mut ui), None);
    ui.press("palette").unwrap();

    // Leaving the view while open takes the popup and its keys along.
    let popups = ui
        .app()
        .world()
        .entities_with::<rndr_core::AnchoredPopup>()
        .len();
    rndr_kit::update::<Desk, _>(ui.app().world_mut(), |d| d.palette = false);
    ui.frame();
    let world = ui.app().world();
    assert_eq!(
        world.entities_with::<rndr_core::AnchoredPopup>().len(),
        popups - 1
    );
    assert!(palette_texts(world).is_none());
    let _ = ui.run("key mod+k\nkey mod+shift+t");
    assert!(ui.screen().picked.is_empty());
}

// ---- The outline tree --------------------------------------------------------

#[derive(Default)]
struct Outline {
    shown: i32,
    did: Vec<String>,
    src_open: bool,
}

#[derive(Clone)]
enum Ol {
    Show(i32),
    Edit(i32),
}

impl UiConsumer for Outline {
    type Action = Ol;

    #[view]
    fn view(&self) -> View<Ol> {
        Column {
            height: Fill,
            tree: Tree {
                label: "Outline",
                selected: self.shown,
                on_select: Show,
                on_activate: Edit,
                src: TreeBranch {
                    label: "src",
                    value: 1,
                    icon: Folder,
                    open: self.src_open,
                    main: TreeItem("main.rs", value = 2, icon = File),
                    deep: TreeBranch {
                        label: "deep",
                        value: 3,
                        inner: TreeItem("inner.rs", value = 4),
                    },
                    locked: TreeItem("locked.rs", value = 5, enabled = false),
                },
                readme: TreeItem("README.md", value = 6, badge = "new"),
            },
        }
    }

    fn handle(&mut self, action: Ol, _: &mut Cx<Self>) {
        match action {
            Ol::Show(id) => {
                self.shown = id;
                self.did.push(format!("show {id}"));
            }
            Ol::Edit(id) => self.did.push(format!("edit {id}")),
        }
    }
}

fn outline() -> Harness<Outline> {
    let mut ui = Harness::build(Outline::default(), (360.0, 360.0), |_| {});
    ui.frame();
    ui
}

#[test]
fn a_tree_selects_and_activates_by_value_and_opens_with_the_keys() {
    let mut ui = outline();
    assert_eq!(rndr_kit::problems::<Outline>(ui.app().world()), []);
    ui.run("press tree/readme").unwrap();
    assert_eq!(ui.screen().did, ["show 6"]);
    let error = ui.press("tree/src/main").unwrap_err();
    assert!(error.contains("closed"), "{error}");

    // Select the branch, open it with the arrow key, then pick and activate.
    ui.run("press tree/src\nkey right\npress tree/src/main\nkey enter")
        .unwrap();
    assert_eq!(ui.screen().did, ["show 6", "show 1", "show 2", "edit 2"]);
    let error = ui.press("tree/src/locked").unwrap_err();
    assert!(error.contains("disabled"), "{error}");
    // Selecting the selected node sends nothing.
    ui.run("press tree/src/main").unwrap();
    assert_eq!(ui.screen().did.len(), 4);
    // The arrow keys move focus and Space selects; Left goes up to the
    // branch, then closes it.
    ui.run("key down\nkey space\nkey left\nkey left").unwrap();
    assert_eq!(ui.screen().did[4..], ["show 3"]);
    assert!(ui.press("tree/src/main").is_err(), "closed again");
}

#[test]
fn a_tree_remembers_its_branches_and_follows_the_app() {
    let mut ui = outline();
    ui.run("press tree/src\nkey right").unwrap();
    // A sync for another reason keeps what the user opened.
    ui.run("press tree/readme\npress tree/src/main").unwrap();
    assert_eq!(ui.screen().shown, 2);

    // A new `open` from the app wins; the same one again changes nothing.
    rndr_kit::update::<Outline, _>(ui.app().world_mut(), |f| f.src_open = true);
    ui.frame();
    ui.press("tree/src/main").unwrap();
    rndr_kit::update::<Outline, _>(ui.app().world_mut(), |f| f.src_open = false);
    ui.frame();
    assert!(ui.press("tree/src/main").is_err(), "the app closed it");

    // Selecting a hidden node from the app shows it, and is not sent back.
    let did = ui.screen().did.len();
    rndr_kit::update::<Outline, _>(ui.app().world_mut(), |f| f.shown = 4);
    ui.frame();
    ui.frame();
    assert_eq!(ui.screen().did.len(), did, "no echo");
    ui.press("tree/src/deep/inner").unwrap();
    assert_eq!(ui.screen().did.len(), did, "already selected");
    // And what it opened on the way stays open across syncs.
    ui.run("press tree/readme\npress tree/src/deep/inner")
        .unwrap();
    assert_eq!(ui.screen().shown, 4);
}

#[derive(Default)]
struct Sketch {
    wide: bool,
    events: Vec<(rndr_kit::PointerKind, [f32; 2])>,
}

#[derive(Clone)]
enum SketchAct {
    Pointer(rndr_kit::PointerEvent),
    Hide,
}

impl UiConsumer for Sketch {
    type Action = SketchAct;

    #[view]
    fn view(&self) -> View<SketchAct> {
        let count = self.events.len();
        Column {
            padding: 10,
            hide: Button("Hide", on_press = Hide),
            pad: if !self.wide {
                Canvas(
                    "Pad",
                    height = 80,
                    draw = move |_, canvas, size| {
                        let side = [size[0].min(count as f32), 1.0];
                        canvas.fill(
                            rndr_paint::Path::polygon(&[[0.0; 2], [side[0], 0.0], side]),
                            rndr_core::Color::WHITE,
                            rndr_paint::FillRule::NonZero,
                        );
                    },
                    on_pointer = Pointer,
                )
            },
        }
    }

    fn handle(&mut self, action: SketchAct, _: &mut Cx<Self>) {
        match action {
            SketchAct::Pointer(event) => self.events.push((event.kind, event.at)),
            SketchAct::Hide => self.wide = true,
        }
    }
}

#[test]
fn a_canvas_reports_a_drag_in_its_own_points_and_draws() {
    use rndr_kit::PointerKind::{Drag, Press, Release};
    let mut ui = Harness::build(Sketch::default(), (320.0, 240.0), |_| {});
    ui.run("drag pad 5,6 40,20 400,300").unwrap();
    assert_eq!(
        ui.screen().events,
        [
            (Press, [5.0, 6.0]),
            (Drag, [40.0, 20.0]),
            (Drag, [400.0, 300.0]),
            (Release, [400.0, 300.0]),
        ],
        "a drag keeps reporting after it leaves"
    );
    ui.drag_on("pad", &[[5.0, 6.0]]).unwrap();
    let input = ui.app().world_mut().resource_mut::<rndr_core::Input>();
    input.unwrap().scroll = [0.0, -32.0];
    ui.frame();
    assert_eq!(
        ui.screen().events.last(),
        Some(&(rndr_kit::PointerKind::Scroll([0.0, -32.0]), [5.0, 6.0]))
    );
    let fills = |ui: &mut Harness<Sketch>| {
        let frame = rndr_paint::frame(ui.app());
        let fill = |d: &&rndr_paint::Placed| matches!(d.op, rndr_paint::Op::Path(_));
        frame.draws.iter().filter(fill).count()
    };
    assert_eq!(fills(&mut ui), 1);
    ui.run("press hide\nwait 1000\ngone pad").unwrap();
    assert_eq!(fills(&mut ui), 0);
    let error = ui.run("drag hide 1,1").unwrap_err().message;
    assert_eq!(error, "`hide` is not a canvas or slider");
}

struct Panel {
    first: bool,
}

#[derive(Clone)]
struct Swap;

impl UiConsumer for Panel {
    type Action = Swap;

    #[view]
    fn view(&self) -> View<Swap> {
        Column {
            swap: Button("Swap", on_press = Swap),
            panel: Column {
                instant: true,
                one: if self.first {
                    Column { text: Text("One") }
                },
                two: if !self.first {
                    Column { text: Text("Two") }
                },
            },
        }
    }

    fn handle(&mut self, _: Swap, _: &mut Cx<Self>) {
        self.first = !self.first;
    }
}

#[test]
fn an_instant_panel_swaps_without_holding_the_old_place() {
    let mut ui = Harness::build(Panel { first: true }, (320.0, 240.0), |_| {});
    let place = |ui: &mut Harness<Panel>, name: &str| {
        let tree = ui.tree();
        let line = tree.lines().find(|l| l.contains(name)).unwrap().to_owned();
        line.split_once('@').unwrap().1.to_owned()
    };
    let one = place(&mut ui, "\"One\"");
    ui.press("swap").unwrap();
    assert_eq!(place(&mut ui, "\"Two\""), one);
}

#[derive(Default)]
struct Pads(Vec<(u32, rndr_kit::PointerKind)>);

impl UiConsumer for Pads {
    type Action = (u32, rndr_kit::PointerKind);

    #[view]
    fn view(&self) -> View<(u32, rndr_kit::PointerKind)> {
        List {
            label: "Pads",
            height: 200,
            pad: for row in 0..3_u32 {
                Row {
                    key: row,
                    draw: Canvas(
                        "Pad",
                        height = 30,
                        draw = move |_, canvas, _| {
                            let side = 10.0 * (row + 1) as f32;
                            canvas.fill(
                                rndr_paint::Path::polygon(&[[0.0; 2], [side, 0.0], [side; 2]]),
                                rndr_core::Color::WHITE,
                                rndr_paint::FillRule::NonZero,
                            );
                        },
                        on_pointer = move |event| (row, event.kind),
                    ),
                }
            },
        }
    }

    fn handle(&mut self, said: Self::Action, _: &mut Cx<Self>) {
        self.0.push(said);
    }
}

#[test]
fn each_canvas_in_a_list_draws_its_own_and_reports_the_pointer() {
    use rndr_kit::PointerKind::{Press, Release};
    let mut ui = Harness::build(Pads::default(), (320.0, 240.0), |_| {});
    ui.run("drag pad/1/draw 5,6").unwrap();
    assert_eq!(ui.screen().0, [(1, Press), (1, Release)]);
    let frame = rndr_paint::frame(ui.app());
    let shapes = frame.draws.iter().filter_map(|d| match &d.op {
        rndr_paint::Op::Path(path) => Some(format!("{path:?}")),
        _ => None,
    });
    let shapes: std::collections::HashSet<_> = shapes.collect();
    assert_eq!(shapes.len(), 3, "{shapes:?}");
}
