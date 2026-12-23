//! Ten thousand rows, of which only those in view are on screen, a menu
//! that acts on all of them and a context menu on each. Run with `--help` to drive it without a window.
use rndr_kit::{view, Shell, UiConsumer, View};

struct Inbox {
    mail: Vec<Mail>,
    selected: Option<u32>,
    open: Option<u32>,
    unread_only: bool,
}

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
}

impl UiConsumer for Inbox {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let unread = self.mail.iter().filter(|m| !m.read).count();
        let opened = self.open.and_then(|id| self.mail.get(id as usize));
        Column {
            gap: 8,
            padding: 16,
            height: Fill,
            header: Row {
                align: Center,
                title: Text("Inbox: {unread} unread", role = Title),
                push: Spacer,
                mail: Menu {
                    label: "Mail",
                    tooltip: "Act on every message",
                    all_read: MenuItem(
                        "Mark all read",
                        shortcut = "Ctrl+Shift+R",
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
            list: List {
                label: "Messages",
                row_height: 40,
                selected: self.selected,
                on_select: Select,
                on_activate: Open,
                rows: for mail in self.mail.iter().filter(|m| !self.unread_only || !m.read) {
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
            },
        }
    }

    fn handle(&mut self, action: Act) {
        match action {
            Act::Select(id) => self.selected = Some(id),
            Act::Open(id) => self.open = Some(id),
            Act::Read(id, read) => {
                if let Some(mail) = self.mail.get_mut(id as usize) {
                    mail.read = read;
                }
            }
            Act::AllRead => self.mail.iter_mut().for_each(|m| m.read = true),
            Act::UnreadOnly(only) => self.unread_only = only,
        }
    }
}

fn main() {
    let names = ["Ada", "Grace", "Linus", "Margaret", "Ken"];
    let mail = (0..10_000)
        .map(|id| Mail {
            id,
            from: names[id as usize % names.len()].into(),
            subject: format!("Message number {id}"),
            read: id % 3 == 0,
        })
        .collect();
    let inbox = Inbox {
        mail,
        selected: None,
        open: None,
        unread_only: false,
    };
    Shell::new(inbox).title("Inbox").size(480.0, 360.0).run();
}
