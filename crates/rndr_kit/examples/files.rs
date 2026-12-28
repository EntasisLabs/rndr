//! A file browser: the folder it is run in as a tree, and the files opened
//! from it beside it, as tabs that can be dragged into panes side by side.
//! Each opens in a code editor; once edited, the changes show under it.
//! Nothing is written back to disk.
//!
//! ```text
//! cargo run -p rndr_kit --example files                  # this folder
//! cargo run -p rndr_kit --example files -- --tree        # print it
//! ```
//!
//! A tree as deep as the data is built in a function with the builders;
//! the view puts its root in the `Tree`.

use std::fs;
use std::path::{Path, PathBuf};

use rndr_kit::{view, Cx, IntoKey, IntoView, Rows, Shell, TreeBranch, TreeItem, UiConsumer, View};

/// Folders this deep and no deeper are read, and this many entries at most.
const DEPTH: usize = 5;
const MOST: usize = 4000;
/// Files this big or smaller are shown.
const PREVIEW: u64 = 64 * 1024;

struct Entry {
    name: String,
    path: PathBuf,
    dir: bool,
    size: u64,
    /// The entries in a folder, by index: folders first, then by name.
    kids: Vec<usize>,
}

/// A file opened from the tree: what it held, and what it holds now.
struct Open {
    entry: usize,
    original: String,
    text: String,
    /// Whether it is small text that can be edited.
    editable: bool,
}

struct Files {
    entries: Vec<Entry>,
    shown: usize,
    /// Files opened, in the order they were.
    open: Vec<Open>,
    /// The open file in front.
    front: Option<usize>,
    share: f64,
}

#[derive(Clone)]
enum Act {
    Show(usize),
    Open(usize),
    Front(usize),
    Close(usize),
    Edit(usize, String),
    Resize(f64),
}

impl UiConsumer for Files {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Split {
            ratio: self.share,
            min: 200,
            on_resize: Resize,
            files: Tree {
                label: "Files",
                selected: self.shown,
                on_select: Show,
                on_activate: Open,
                root: self.node(0, true),
            },
            detail: self.detail(),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Show(i) => self.shown = i,
            Act::Open(i) if !self.entries[i].dir => {
                if !self.open.iter().any(|open| open.entry == i) {
                    let (text, editable) = preview(&self.entries[i]);
                    let original = text.clone();
                    self.open.push(Open {
                        entry: i,
                        original,
                        text,
                        editable,
                    });
                }
                self.front = Some(i);
            }
            Act::Open(_) => {}
            Act::Front(i) => self.front = Some(i),
            Act::Edit(i, text) => {
                if let Some(open) = self.open.iter_mut().find(|open| open.entry == i) {
                    open.text = text;
                }
            }
            Act::Close(i) => {
                self.open.retain(|open| open.entry != i);
                if self.front == Some(i) {
                    self.front = None;
                }
            }
            Act::Resize(share) => self.share = share,
        }
    }
}

impl Files {
    /// The entry at `i`, and everything in it: a function, so it can call
    /// itself for each folder inside.
    fn node(&self, i: usize, open: bool) -> View<Act> {
        let entry = &self.entries[i];
        if !entry.dir {
            let icon = rndr_kit::Icon::File;
            return TreeItem::new(entry.name.as_str())
                .value(i)
                .icon(icon)
                .into_view();
        }
        let mut kids = Rows::new();
        for &kid in &entry.kids {
            kids.push(kid.into_key(), self.node(kid, false));
        }
        let badge = match entry.kids.len() {
            0 => String::new(),
            n => n.to_string(),
        };
        TreeBranch::new()
            .label(entry.name.as_str())
            .value(i)
            .icon(rndr_kit::Icon::Folder)
            .badge(badge)
            .open(open)
            .rows("in", kids)
            .into_view()
    }

    #[view]
    fn detail(&self) -> View<Act> {
        let entry = &self.entries[self.shown];
        let what = match (entry.dir, entry.kids.len()) {
            (true, 1) => "Folder, 1 item".to_string(),
            (true, n) => format!("Folder, {n} items"),
            (false, _) => format!("{} bytes", entry.size),
        };
        Column {
            height: Fill,
            about: Column {
                padding: 16,
                gap: 4,
                name: Text(&entry.name, role = Title),
                what: Text(what, role = Secondary),
            },
            hint: if self.open.is_empty() {
                Column {
                    padding: 16,
                    text: Text("Press Enter on a file to open it.", role = Secondary),
                }
            },
            open: Workspace {
                label: "Open files",
                selected: self.front,
                on_select: Front,
                on_close: Close,
                rows: for file in &self.open {
                    Document {
                        key: file.entry,
                        label: self.entries[file.entry].name.as_str(),
                        icon: File,
                        dirty: file.text != file.original,
                        code: CodeEditor(
                            self.entries[file.entry].name.as_str(),
                            value = &file.text,
                            readonly = !file.editable,
                            on_change = Edit(file.entry),
                        ),
                        changes: if file.text != file.original {
                            Diff("Changes", before = &file.original, after = &file.text)
                        },
                    }
                },
            },
        }
    }
}

/// A small text file, and whether it can be edited; or why there is none.
fn preview(entry: &Entry) -> (String, bool) {
    if entry.size > PREVIEW {
        return ("Too big to show.".into(), false);
    }
    match fs::read(&entry.path).map(String::from_utf8) {
        Ok(Ok(text)) => (text, true),
        Ok(Err(_)) => ("Not text.".into(), false),
        Err(error) => (format!("Can't read it: {error}"), false),
    }
}

/// Read `path` and what is in it into `entries`, and return its index.
fn read(path: &Path, depth: usize, entries: &mut Vec<Entry>) -> usize {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let meta = fs::metadata(path).ok();
    let dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let index = entries.len();
    entries.push(Entry {
        name,
        path: path.to_path_buf(),
        dir,
        size: meta.map_or(0, |m| m.len()),
        kids: Vec::new(),
    });
    if !dir || depth == DEPTH {
        return index;
    }
    let mut inside: Vec<(bool, String, PathBuf)> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // Hidden files and build output would bury the rest.
            let skip = name.starts_with('.') || name == "target";
            let dir = e.file_type().is_ok_and(|t| t.is_dir());
            (!skip).then(|| (!dir, name.to_lowercase(), e.path()))
        })
        .collect();
    inside.sort();
    let mut kids = Vec::new();
    for (_, _, path) in inside {
        if entries.len() >= MOST {
            break;
        }
        kids.push(read(&path, depth + 1, entries));
    }
    entries[index].kids = kids;
    index
}

fn main() {
    let start = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut entries = Vec::new();
    read(&start, 0, &mut entries);
    let app = Files {
        entries,
        shown: 0,
        open: Vec::new(),
        front: None,
        share: 0.4,
    };
    Shell::new(app)
        .title("Files")
        .size(900.0, 600.0)
        .min_size(560.0, 360.0)
        .run();
}
