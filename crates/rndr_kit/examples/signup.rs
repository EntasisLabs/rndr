//! A form that checks itself when it is sent: each field says what is
//! wrong under it, and focus goes to the first that needs fixing. Once it
//! is right, a page says so. Run with `--help` to drive it without a
//! window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

#[derive(Default)]
struct SignUp {
    name: String,
    email: String,
    about: String,
    /// Errors show once the form has been sent, not while it is filled in.
    tried: bool,
    joined: bool,
}

#[derive(Clone)]
enum Act {
    Name(String),
    Email(String),
    About(String),
    Join,
    Back,
}

/// The most `about` can say.
const ABOUT: usize = 140;

impl SignUp {
    fn name_error(&self) -> Option<&'static str> {
        (self.tried && self.name.trim().is_empty()).then_some("Enter your name")
    }

    fn email_error(&self) -> Option<&'static str> {
        let email = self.email.trim();
        let (user, host) = email.split_once('@').unwrap_or_default();
        let ok = !user.is_empty() && host.contains('.');
        (self.tried && !ok).then_some("Enter an email address, like ada@example.com")
    }

    fn about_error(&self) -> Option<String> {
        let over = self.about.chars().count().saturating_sub(ABOUT);
        (over > 0).then(|| format!("{over} characters too long"))
    }

    fn is_valid(&self) -> bool {
        self.name_error().is_none() && self.email_error().is_none() && self.about_error().is_none()
    }
}

impl UiConsumer for SignUp {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let left = ABOUT.saturating_sub(self.about.chars().count());
        let pages = std::iter::once(false).chain(self.joined.then_some(true));
        Column {
            padding: 16,
            height: Fill,
            pages: Pages {
                on_back: Back,
                pages: for joined in pages {
                    if joined {
                        Page {
                            key: "welcome",
                            title: "Welcome, {self.name.trim()}",
                            gap: 8,
                            sent: Text(
                                "We sent a message to {self.email.trim()}.",
                                role = Secondary,
                            ),
                        }
                    } else {
                        Page {
                            key: "join",
                            title: "Join",
                            form: Form {
                                gap: 12,
                                submit: "Join",
                                on_submit: Join,
                                name: TextField(
                                    "Name",
                                    value = &self.name,
                                    placeholder = "Ada Lovelace",
                                    error = self.name_error(),
                                    on_change = Name,
                                ),
                                email: TextField(
                                    "Email",
                                    value = &self.email,
                                    placeholder = "ada@example.com",
                                    help = "Only to sign in. We send nothing else.",
                                    error = self.email_error(),
                                    on_change = Email,
                                ),
                                about: TextArea(
                                    "About you",
                                    value = &self.about,
                                    placeholder = "A line or two, if you like",
                                    min_lines = 2,
                                    help = "{left} characters left",
                                    error = self.about_error(),
                                    on_change = About,
                                ),
                            },
                        }
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Name(name) => self.name = name,
            Act::Email(email) => self.email = email,
            Act::About(about) => self.about = about,
            Act::Join => {
                self.tried = true;
                self.joined = self.is_valid();
            }
            Act::Back => self.joined = false,
        }
    }
}

fn main() {
    Shell::new(SignUp::default())
        .title("Join")
        .size(420.0, 460.0)
        .run();
}
