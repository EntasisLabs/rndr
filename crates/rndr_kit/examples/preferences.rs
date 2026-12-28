//! A preferences window: settings sections with switches and a select, a
//! row that pushes a page, and shortcut recorders whose keys the app binds.
//! Run with `--help` to drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Theme {
    Light,
    Dark,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Screen {
    Main,
    Privacy,
}

struct Preferences {
    pages: Vec<Screen>,
    launch: bool,
    updates: bool,
    theme: Theme,
    compact: bool,
    reduce: bool,
    crash_reports: bool,
    analytics: bool,
    search: Option<String>,
    sidebar: Option<String>,
    said: String,
}

#[derive(Clone)]
enum Act {
    Launch(bool),
    Updates(bool),
    Theme(Theme),
    Compact(bool),
    Reduce(bool),
    Open(Screen),
    Back,
    Crashes(bool),
    Analytics(bool),
    BindSearch(String),
    ClearSearch,
    BindSidebar(String),
    ClearSidebar,
    Search,
    Sidebar,
}

impl UiConsumer for Preferences {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            pages: Pages {
                on_back: Back,
                stack: for screen in &self.pages {
                    match screen {
                        Screen::Main => Page {
                            key: "main",
                            title: "Preferences",
                            body: Scroll {
                                gap: 28,
                                padding: 20,
                                height: Fill,
                                general: SettingsSection {
                                    title: "General",
                                    gap: 12,
                                    launch: SettingsRow {
                                        title: "Open at login",
                                        detail: "Start when you sign in.",
                                        control: Switch(
                                            "Open at login",
                                            checked = self.launch,
                                            on_change = Launch,
                                        ),
                                    },
                                    updates: SettingsRow {
                                        title: "Check for updates",
                                        detail: "Look for a new version once a day.",
                                        control: Switch(
                                            "Check for updates",
                                            checked = self.updates,
                                            on_change = Updates,
                                        ),
                                    },
                                    privacy: NavigationRow(
                                        "Privacy",
                                        value = self.privacy(),
                                        on_press = Open(Screen::Privacy),
                                    ),
                                },
                                appearance: SettingsSection {
                                    title: "Appearance",
                                    gap: 12,
                                    theme: SettingsRow {
                                        title: "Theme",
                                        control: Select(
                                            "Theme",
                                            options = [
                                                (Theme::Light, "Light"),
                                                (Theme::Dark, "Dark"),
                                                (Theme::System, "System"),
                                            ],
                                            selected = self.theme,
                                            on_change = Theme,
                                        ),
                                    },
                                    compact: SettingsRow {
                                        title: "Compact lists",
                                        detail: "Fit more rows on screen.",
                                        control: Switch(
                                            "Compact lists",
                                            checked = self.compact,
                                            on_change = Compact,
                                        ),
                                    },
                                    reduce: SettingsRow {
                                        title: "Reduce motion",
                                        control: Switch(
                                            "Reduce motion",
                                            checked = self.reduce,
                                            on_change = Reduce,
                                        ),
                                    },
                                },
                                shortcuts: SettingsSection {
                                    title: "Shortcuts",
                                    detail: "Click a field, then press the keys.",
                                    gap: 12,
                                    search: SettingsRow {
                                        title: "Search",
                                        keys: ShortcutRecorder(
                                            "Search",
                                            keys = self.search.as_deref(),
                                            on_change = BindSearch,
                                            on_clear = ClearSearch,
                                        ),
                                    },
                                    sidebar: SettingsRow {
                                        title: "Toggle sidebar",
                                        keys: ShortcutRecorder(
                                            "Toggle sidebar",
                                            keys = self.sidebar.as_deref(),
                                            on_change = BindSidebar,
                                            on_clear = ClearSidebar,
                                        ),
                                    },
                                },
                                said: Text(&self.said, role = Secondary),
                            },
                            search: if let Some(keys) = &self.search {
                                Shortcut(keys, on_press = Search)
                            },
                            sidebar: if let Some(keys) = &self.sidebar {
                                Shortcut(keys, on_press = Sidebar)
                            },
                        },
                        Screen::Privacy => Page {
                            key: "privacy",
                            title: "Privacy",
                            body: Column {
                                gap: 20,
                                padding: 20,
                                sharing: SettingsSection {
                                    title: "Sharing",
                                    detail: "What the app sends, and only when you say so.",
                                    gap: 12,
                                    crashes: SettingsRow {
                                        title: "Crash reports",
                                        detail: "Send a report when the app quits unexpectedly.",
                                        control: Switch(
                                            "Crash reports",
                                            checked = self.crash_reports,
                                            on_change = Crashes,
                                        ),
                                    },
                                    analytics: SettingsRow {
                                        title: "Usage statistics",
                                        control: Switch(
                                            "Usage statistics",
                                            checked = self.analytics,
                                            on_change = Analytics,
                                        ),
                                    },
                                },
                            },
                        },
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Launch(on) => self.launch = on,
            Act::Updates(on) => self.updates = on,
            Act::Theme(theme) => self.theme = theme,
            Act::Compact(on) => self.compact = on,
            Act::Reduce(on) => self.reduce = on,
            Act::Open(screen) => self.pages.push(screen),
            Act::Back => {
                self.pages.pop();
            }
            Act::Crashes(on) => self.crash_reports = on,
            Act::Analytics(on) => self.analytics = on,
            Act::BindSearch(keys) => {
                self.said = format!("Search is now {keys}");
                self.search = Some(keys);
            }
            Act::ClearSearch => {
                self.said = "Search has no shortcut".into();
                self.search = None;
            }
            Act::BindSidebar(keys) => {
                self.said = format!("Toggle sidebar is now {keys}");
                self.sidebar = Some(keys);
            }
            Act::ClearSidebar => {
                self.said = "Toggle sidebar has no shortcut".into();
                self.sidebar = None;
            }
            Act::Search => self.said = "Searched".into(),
            Act::Sidebar => self.said = "Toggled the sidebar".into(),
        }
    }
}

impl Preferences {
    /// What the Privacy row says it shares.
    fn privacy(&self) -> &'static str {
        match (self.crash_reports, self.analytics) {
            (false, false) => "Nothing shared",
            (true, false) => "Crash reports",
            (false, true) => "Usage statistics",
            (true, true) => "Reports and statistics",
        }
    }
}

fn main() {
    let prefs = Preferences {
        pages: vec![Screen::Main],
        launch: true,
        updates: true,
        theme: Theme::System,
        compact: false,
        reduce: false,
        crash_reports: true,
        analytics: false,
        search: Some("Mod+K".into()),
        sidebar: None,
        said: String::new(),
    };
    Shell::new(prefs)
        .title("Preferences")
        .size(560.0, 760.0)
        .run();
}
