//! A notes app in the shape of most desktop apps: a sidebar of places down
//! the left, then a split of the notes in that place and the open note,
//! with a sash the user drags. Tags are rows the sidebar follows as they
//! come and go. Drag notes to reorder them, and drop text files on the
//! list to add them. File › Open… and Export… use the platform's dialogs with
//! the `dialog` feature. Run with `--help` to drive it without a window.
use std::path::PathBuf;

use rndr_kit::{view, Cx, FileDialog, FileFilter, Move, Shell, UiConsumer, View};

#[derive(Clone, Copy, PartialEq)]
enum Place {
    All,
    Starred,
    Tag(usize),
    Trash,
}

struct Notes {
    notes: Vec<Note>,
    tags: Vec<String>,
    place: Place,
    open: Option<u32>,
    /// The list's share of the split, which the app keeps.
    share: f64,
    next: u32,
    /// What the last open or export said, until it is closed.
    said: Option<String>,
}

struct Note {
    id: u32,
    body: String,
    starred: bool,
    tag: Option<usize>,
    trashed: bool,
}

impl Note {
    /// Its first line, which the list shows as its title.
    fn title(&self) -> &str {
        match self.body.lines().next().map(str::trim) {
            Some(line) if !line.is_empty() => line,
            _ => "New note",
        }
    }

    /// What follows the title, on one line.
    fn preview(&self) -> String {
        let rest: Vec<&str> = self.body.lines().skip(1).map(str::trim).collect();
        rest.join(" ").trim().to_string()
    }
}

#[derive(Clone)]
enum Act {
    Go(Place),
    Open(u32),
    Edit(u32, String),
    Star(u32, bool),
    Trash(u32),
    New,
    Resize(f64),
    Import,
    Read(PathBuf),
    ReadAll(Vec<PathBuf>),
    Imported(String),
    Export(u32),
    Write(u32, PathBuf),
    Say(String),
    Hush,
    Reorder(Move<u32>),
}

impl UiConsumer for Notes {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let open = self.shown().into_iter().find(|n| Some(n.id) == self.open);
        let trashable = open.filter(|n| !n.trashed).map(|n| n.id);
        Column {
            height: Fill,
            menus: MenuBar {
                file: Menu {
                    label: "File",
                    new: MenuItem("New note", keys = "Mod+N", on_pick = New),
                    import: MenuItem("Open…", keys = "Mod+O", on_pick = Import),
                    export: MenuItem(
                        "Export…",
                        keys = "Mod+E",
                        enabled = open.is_some(),
                        on_pick = Export(open.map_or(0, |n| n.id)),
                    ),
                    line: Divider,
                    trash: MenuItem(
                        "Move to Trash",
                        keys = "Mod+Backspace",
                        enabled = trashable.is_some(),
                        on_pick = Trash(trashable.unwrap_or_default()),
                    ),
                },
                go: Menu {
                    label: "Go",
                    all: MenuItem("All notes", keys = "Mod+1", on_pick = Go(Place::All)),
                    starred: MenuItem("Starred", keys = "Mod+2", on_pick = Go(Place::Starred)),
                    trash: MenuItem("Trash", keys = "Mod+3", on_pick = Go(Place::Trash)),
                },
            },
            // Mod+K: every menu item, then a jump to any note.
            palette: Palette {
                heading: Text("Notes"),
                notes: for note in self.notes.iter().filter(|n| !n.trashed) {
                    MenuItem(note.title(), key = note.id, on_pick = Open(note.id))
                },
            },
            said: if let Some(said) = &self.said {
                Toast(said, on_close = Hush)
            },
            main: Row {
                height: Fill,
                nav: Sidebar {
                    title: "Notes",
                    selected: self.place,
                    on_select: Go,
                    all: SidebarItem("All notes", value = Place::All, icon = File),
                    starred: SidebarItem("Starred", value = Place::Starred, icon = Star),
                    tags: SidebarSection {
                        title: "Tags",
                        list: for (i, tag) in self.tags.iter().enumerate() {
                            SidebarItem(tag, key = i, value = Place::Tag(i), icon = Tag)
                        },
                    },
                    trash: SidebarItem("Trash", value = Place::Trash, icon = Trash2, pinned = true),
                },
                body: Split {
                    ratio: self.share,
                    min: 200,
                    on_resize: Resize,
                    list: self.list(),
                    note: self.note(),
                },
            },
        }
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        let text = || FileFilter::new("Text", ["txt", "md"]);
        match action {
            Act::Import => cx.pick_file(FileDialog::open().filter(text()), Act::Read),
            // Files are read and written off the UI thread.
            Act::Read(path) => {
                cx.spawn(async move {
                    match std::fs::read_to_string(&path) {
                        Ok(body) => Act::Imported(body),
                        Err(error) => Act::Say(format!("Couldn't open it: {error}")),
                    }
                });
            }
            Act::ReadAll(paths) => {
                for path in paths {
                    self.handle(Act::Read(path), cx);
                }
            }
            Act::Imported(body) => {
                self.handle(Act::New, cx);
                if let Some(note) = self.notes.first_mut() {
                    note.body = body;
                }
            }
            Act::Export(id) => {
                let Some(note) = self.notes.iter().find(|n| n.id == id) else {
                    return;
                };
                let name = format!("{}.txt", note.title());
                let dialog = FileDialog::save().filter(text()).file_name(name);
                cx.pick_file(dialog, move |path| Act::Write(id, path));
            }
            Act::Write(id, path) => {
                let Some(note) = self.notes.iter().find(|n| n.id == id) else {
                    return;
                };
                let body = note.body.clone();
                cx.spawn(async move {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    match std::fs::write(&path, body) {
                        Ok(()) => Act::Say(format!("Exported to {name}")),
                        Err(error) => Act::Say(format!("Couldn't export it: {error}")),
                    }
                });
            }
            Act::Say(said) => self.said = Some(said),
            Act::Hush => self.said = None,
            // The list shows some of the notes; their ids place the move among all.
            Act::Reorder(moved) => {
                moved.apply_by_key(&mut self.notes, |n| n.id);
            }
            Act::Go(place) => {
                self.place = place;
                self.open = self.shown().first().map(|n| n.id);
            }
            Act::Open(id) => {
                // The palette opens notes from anywhere; show where it is.
                if !self.shown().iter().any(|n| n.id == id) {
                    self.place = Place::All;
                }
                self.open = Some(id);
            }
            Act::Edit(id, body) => {
                if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
                    note.body = body;
                }
            }
            Act::Star(id, starred) => {
                if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
                    note.starred = starred;
                }
            }
            Act::Trash(id) => {
                if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
                    note.trashed = true;
                }
                self.open = self.shown().first().map(|n| n.id);
            }
            Act::New => {
                let tag = match self.place {
                    Place::Tag(tag) => Some(tag),
                    _ => None,
                };
                self.next += 1;
                self.notes.insert(
                    0,
                    Note {
                        id: self.next,
                        body: String::new(),
                        starred: self.place == Place::Starred,
                        tag,
                        trashed: false,
                    },
                );
                if self.place == Place::Trash {
                    self.place = Place::All;
                }
                self.open = Some(self.next);
            }
            Act::Resize(share) => self.share = share,
        }
    }
}

impl Notes {
    /// The notes in the place the sidebar shows.
    fn shown(&self) -> Vec<&Note> {
        let notes = self.notes.iter();
        match self.place {
            Place::All => notes.filter(|n| !n.trashed).collect(),
            Place::Starred => notes.filter(|n| n.starred && !n.trashed).collect(),
            Place::Tag(tag) => notes.filter(|n| n.tag == Some(tag) && !n.trashed).collect(),
            Place::Trash => notes.filter(|n| n.trashed).collect(),
        }
    }

    fn place_name(&self) -> &str {
        match self.place {
            Place::All => "All notes",
            Place::Starred => "Starred",
            Place::Tag(tag) => &self.tags[tag],
            Place::Trash => "Trash",
        }
    }

    /// The notes in this place, and a button for a new one.
    #[view]
    fn list(&self) -> View<Act> {
        // Text files dragged in from the desktop become notes.
        DropZone {
            accepts: ["txt", "md"],
            on_drop: ReadAll,
            padding: 12,
            gap: 8,
            height: Fill,
            header: Row {
                align: Center,
                title: Text(self.place_name(), role = Title),
                push: Spacer,
                new: Button("New note", on_press = New),
            },
            notes: List {
                label: "Notes",
                empty: "No notes here",
                row_height: 48,
                height: Fill,
                selected: self.open,
                on_select: Open,
                on_move: Reorder,
                rows: for note in self.shown() {
                    Column {
                        key: note.id,
                        padding: 6,
                        gap: 2,
                        title: Text(note.title(), role = Label),
                        preview: Text(note.preview(), role = Secondary),
                    }
                },
            },
        }
    }

    /// The open note, or a hint when none is.
    #[view]
    fn note(&self) -> View<Act> {
        let open = self.shown().into_iter().find(|n| Some(n.id) == self.open);
        match open {
            Some(note) => Column {
                padding: 12,
                gap: 8,
                height: Fill,
                header: Row {
                    align: Center,
                    gap: 8,
                    star: Checkbox("Starred", checked = note.starred, on_change = Star(note.id)),
                    push: Spacer,
                    trash: if !note.trashed {
                        Button("Move to Trash", on_press = Trash(note.id))
                    },
                },
                body: TextArea(
                    "Note",
                    value = &note.body,
                    min_lines = 12,
                    max_lines = 30,
                    on_change = Edit(note.id),
                ),
            },
            None => Column {
                padding: 12,
                hint: Text("Pick a note, or make a new one", role = Secondary),
            },
        }
    }
}

fn main() {
    let tags: Vec<String> = ["Work", "Home", "Ideas"].map(String::from).into();
    let note = |id, body: &str, starred, tag| Note {
        id,
        body: body.into(),
        starred,
        tag,
        trashed: false,
    };
    let notes = vec![
        note(
            1,
            "Launch checklist\nShip the sidebar\nWrite the release notes",
            true,
            Some(0),
        ),
        note(2, "Groceries\nCoffee, oats, lemons", false, Some(1)),
        note(
            3,
            "Window frames\nA split that keeps its share",
            true,
            Some(2),
        ),
        note(4, "Standup\nDemo the notes app", false, Some(0)),
    ];
    let app = Notes {
        notes,
        tags,
        place: Place::All,
        open: Some(1),
        share: 0.38,
        next: 4,
        said: None,
    };
    Shell::new(app)
        .title("Notes")
        .size(900.0, 560.0)
        .min_size(640.0, 400.0)
        .run();
}
