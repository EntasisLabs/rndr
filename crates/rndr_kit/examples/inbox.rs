//! Ten thousand rows, loaded off the UI thread, of which only those in view
//! are on screen, a menu that acts on all of them and a context menu on
//! each. Run with `--help` to drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

struct Inbox {
    /// `None` until it has loaded.
    mail: Option<Vec<Mail>>,
    selected: Option<u32>,
    open: Option<u32>,
    unread_only: bool,
}

#[derive(Clone)]
struct Mail {
    id: u32,
    from: String,
    subject: String,
    read: bool,
}

#[derive(Clone)]
enum Act {
    Select(u32),
    Open(u32),
    Read(u32, bool),
    AllRead,
    UnreadOnly(bool),
    Loaded(Vec<Mail>),
    CopySubject(u32),
}

impl UiConsumer for Inbox {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let mail = self.mail.as_deref().unwrap_or_default();
        let unread = mail.iter().filter(|m| !m.read).count();
        let opened = self.open.and_then(|id| mail.get(id as usize));
        let title = match self.mail {
            Some(_) => format!("Inbox: {unread} unread"),
            None => "Inbox".to_string(),
        };
        Column {
            gap: 8,
            padding: 16,
            height: Fill,
            header: Row {
                align: Center,
                title: Text(&title, role = Title),
                push: Spacer,
                mail: Menu {
                    label: "Mail",
                    tooltip: "Act on every message",
                    all_read: MenuItem(
                        "Mark all read",
                        keys = "Mod+Shift+R",
                        enabled = unread > 0,
                        on_pick = AllRead,
                    ),
                    line: Divider,
                    heading: Text("Show"),
                    every: MenuItem(
                        "All",
                        checked = !self.unread_only,
                        on_pick = UnreadOnly(false),
                    ),
                    unread: MenuItem(
                        "Unread",
                        checked = self.unread_only,
                        on_pick = UnreadOnly(true),
                    ),
                },
            },
            open: if let Some(mail) = opened {
                Text("Open: {mail.subject}", role = Secondary)
            },
            loading: if self.mail.is_none() {
                Spinner("Loading mail")
            },
            list: if self.mail.is_some() {
                List {
                    label: "Messages",
                    row_height: 40,
                    selected: self.selected,
                    on_select: Select,
                    on_activate: Open,
                    rows: for mail in mail.iter().filter(|m| !self.unread_only || !m.read) {
                        Row {
                            key: mail.id,
                            gap: 8,
                            align: Center,
                            padding: 8,
                            from: Text(&mail.from, role = Label),
                            subject: Text(&mail.subject, role = Secondary),
                            push: Spacer,
                            read: Checkbox("Read", checked = mail.read, on_change = Read(mail.id)),
                            menu: ContextMenu {
                                open: MenuItem("Open", on_pick = Open(mail.id)),
                                copy: MenuItem("Copy subject", on_pick = CopySubject(mail.id)),
                                mark: MenuItem(
                                    if mail.read {
                                        "Mark unread"
                                    } else {
                                        "Mark read"
                                    },
                                    on_pick = Read(mail.id, !mail.read),
                                ),
                            },
                        }
                    },
                }
            },
        }
    }

    fn start(&mut self, cx: &mut Cx<Self>) {
        cx.spawn(async {
            // Stands in for a slow disk or server.
            rndr_core::sleep(std::time::Duration::from_millis(400)).await;
            Act::Loaded(load())
        });
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        let mail = self.mail.as_deref_mut().unwrap_or_default();
        match action {
            Act::Select(id) => self.selected = Some(id),
            Act::Open(id) => self.open = Some(id),
            Act::Read(id, read) => {
                if let Some(mail) = mail.get_mut(id as usize) {
                    mail.read = read;
                }
            }
            Act::AllRead => mail.iter_mut().for_each(|m| m.read = true),
            Act::UnreadOnly(only) => self.unread_only = only,
            Act::Loaded(loaded) => self.mail = Some(loaded),
            Act::CopySubject(id) => {
                if let Some(mail) = mail.get(id as usize) {
                    cx.copy(mail.subject.clone());
                }
            }
        }
    }
}

/// The mailbox, as a slow disk or server would give it.
fn load() -> Vec<Mail> {
    let names = ["Ada", "Grace", "Linus", "Margaret", "Ken"];
    (0..10_000)
        .map(|id| Mail {
            id,
            from: names[id as usize % names.len()].into(),
            subject: format!("Message number {id}"),
            read: id % 3 == 0,
        })
        .collect()
}

fn main() {
    let inbox = Inbox {
        mail: None,
        selected: None,
        open: None,
        unread_only: false,
    };
    Shell::new(inbox).title("Inbox").size(480.0, 360.0).run();
}
