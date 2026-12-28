//! Ten thousand rows, streamed in pages from off the UI thread, of which
//! only those in view are on screen, a menu that acts on all of them and a
//! context menu on each. Opening one pushes a page; going back finds the
//! list scrolled and selected as it was. Run with `--help` to drive it
//! without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

struct Inbox {
    /// What has arrived so far.
    mail: Vec<Mail>,
    /// Whether every page has arrived.
    loaded: bool,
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
    Back,
    Read(u32, bool),
    AllRead,
    UnreadOnly(bool),
    Page(Vec<Mail>),
    Loaded,
    CopySubject(u32),
}

impl UiConsumer for Inbox {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let mail = &self.mail;
        let fraction = mail.len() as f32 / TOTAL as f32;
        let unread = mail.iter().filter(|m| !m.read).count();
        let opened = self.open.and_then(|id| mail.get(id as usize));
        let count = match self.loaded {
            true => format!("{unread} unread"),
            false => String::new(),
        };
        // The inbox, then the message open over it, if any.
        let pages = std::iter::once(None).chain(opened.map(Some));
        Column {
            padding: 16,
            height: Fill,
            pages: Pages {
                on_back: Back,
                pages: for page in pages {
                    match page {
                        None => Page {
                            key: "inbox",
                            title: "Inbox",
                            gap: 8,
                            header: self.header(&count, unread),
                            loading: if !self.loaded {
                                Progress("Loading mail", value = fraction)
                            },
                            list: if !mail.is_empty() {
                                self.list()
                            },
                        },
                        Some(mail) => Page {
                            key: "message",
                            title: &mail.subject,
                            gap: 8,
                            from: Text("From {mail.from}", role = Secondary),
                            read: Checkbox("Read", checked = mail.read, on_change = Read(mail.id)),
                            copy: Button("Copy subject", on_press = CopySubject(mail.id)),
                        },
                    }
                },
            },
        }
    }

    fn start(&mut self, cx: &mut Cx<Self>) {
        cx.stream(|pages| async move {
            for start in (0..TOTAL).step_by(PAGE as usize) {
                // Stands in for a slow disk or server.
                rndr_core::sleep(std::time::Duration::from_millis(100)).await;
                if pages.send(Act::Page(page(start))).await.is_err() {
                    return;
                }
            }
            let _ = pages.send(Act::Loaded).await;
        });
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        let mail = &mut self.mail;
        match action {
            Act::Select(id) => self.selected = Some(id),
            Act::Open(id) => self.open = Some(id),
            Act::Back => self.open = None,
            Act::Read(id, read) => {
                if let Some(mail) = mail.get_mut(id as usize) {
                    mail.read = read;
                }
            }
            Act::AllRead => mail.iter_mut().for_each(|m| m.read = true),
            Act::UnreadOnly(only) => self.unread_only = only,
            Act::Page(page) => mail.extend(page),
            Act::Loaded => self.loaded = true,
            Act::CopySubject(id) => {
                if let Some(mail) = mail.get(id as usize) {
                    cx.copy(mail.subject.clone());
                }
            }
        }
    }
}

impl Inbox {
    /// How many are unread, and the menu that acts on every message.
    #[view]
    fn header(&self, count: &str, unread: usize) -> View<Act> {
        Row {
            align: Center,
            count: Text(count, role = Secondary),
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
        }
    }

    /// The messages, filtered.
    #[view]
    fn list(&self) -> View<Act> {
        let mail = &self.mail;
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
    }
}

const TOTAL: u32 = 10_000;
const PAGE: u32 = 1_000;

/// One page of the mailbox, from message `start`.
fn page(start: u32) -> Vec<Mail> {
    let names = ["Ada", "Grace", "Linus", "Margaret", "Ken"];
    (start..start + PAGE)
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
        mail: Vec::new(),
        loaded: false,
        selected: None,
        open: None,
        unread_only: false,
    };
    Shell::new(inbox).title("Inbox").size(480.0, 360.0).run();
}
