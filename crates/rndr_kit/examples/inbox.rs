//! Ten thousand rows, of which only those in view are on screen. Run with
//! `--help` to drive it without a window.
use rndr_kit::{view, Shell, UiConsumer, View};

struct Inbox {
    mail: Vec<Mail>,
    selected: Option<u32>,
    open: Option<u32>,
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
            title: Text("Inbox: {unread} unread", role = Title),
            open: if let Some(mail) = opened {
                Text("Open: {mail.subject}", role = Secondary)
            },
            list: List {
                label: "Messages",
                row_height: 40,
                selected: self.selected,
                on_select: Select,
                on_activate: Open,
                rows: for mail in &self.mail {
                    Row {
                        key: mail.id,
                        gap: 8,
                        align: Center,
                        padding: 8,
                        from: Text(&mail.from, role = Label),
                        subject: Text(&mail.subject, role = Secondary),
                        push: Spacer,
                        read: Checkbox("Read", checked = mail.read, on_change = Read(mail.id)),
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
    };
    Shell::new(inbox).title("Inbox").size(480.0, 360.0).run();
}
