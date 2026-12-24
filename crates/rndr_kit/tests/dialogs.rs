//! Open and save dialogs asked for on `Cx`, answered by the harness.

use std::path::{Path, PathBuf};

use rndr_kit::{view, Cx, FileDialog, FileDialogKind, FileFilter, Harness, UiConsumer, View};

#[derive(Default)]
struct Doc {
    did: Vec<String>,
}

#[derive(Clone)]
enum Act {
    Open,
    SaveAs,
    Both,
    Opened(PathBuf),
    Saved(PathBuf),
}

impl UiConsumer for Doc {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            open: Button("Open…", on_press = Open),
            save: Button("Save As…", on_press = SaveAs),
            both: Button("Both", on_press = Both),
        }
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        let open = || FileDialog::open().filter(FileFilter::new("Text", ["txt", "md"]));
        let save = || {
            FileDialog::save()
                .title("Save the note")
                .file_name("Untitled.txt")
        };
        match action {
            Act::Open => cx.pick_file(open(), Act::Opened),
            Act::SaveAs => cx.pick_file(save(), Act::Saved),
            Act::Both => {
                cx.pick_file(open(), Act::Opened);
                cx.pick_file(save(), Act::Saved);
            }
            Act::Opened(path) => self.did.push(format!("opened {}", path.display())),
            Act::Saved(path) => self.did.push(format!("saved {}", path.display())),
        }
    }
}

fn doc() -> Harness<Doc> {
    let mut ui = Harness::build(Doc::default(), (320.0, 240.0), |_| {});
    ui.frame();
    ui
}

#[test]
fn a_chosen_path_comes_back_to_handle() {
    let mut ui = doc();
    ui.press("open").unwrap();
    assert_eq!(ui.pending(), 1, "waiting on the user");
    let asked = ui.choose_file(Some(Path::new("notes/a.md"))).unwrap();
    assert_eq!(asked.kind, FileDialogKind::Open);
    assert_eq!(asked.filters, [FileFilter::new("Text", ["txt", "md"])]);
    assert_eq!(ui.screen().did, ["opened notes/a.md"]);
    assert_eq!(ui.pending(), 0);

    ui.press("save").unwrap();
    let asked = ui.choose_file(Some(Path::new("b.txt"))).unwrap();
    assert_eq!(asked.kind, FileDialogKind::Save);
    assert_eq!(asked.title, "Save the note");
    assert_eq!(asked.file_name.as_deref(), Some("Untitled.txt"));
    assert_eq!(ui.screen().did, ["opened notes/a.md", "saved b.txt"]);
}

#[test]
fn cancelling_sends_nothing_and_a_second_ask_replaces_the_first() {
    let mut ui = doc();
    ui.press("open").unwrap();
    ui.choose_file(None).unwrap();
    assert!(ui.screen().did.is_empty());
    assert_eq!(ui.pending(), 0, "a cancel is an answer");

    // Asked twice before an answer: the second dialog is the one shown.
    ui.press("both").unwrap();
    let asked = ui.choose_file(Some(Path::new("c.txt"))).unwrap();
    assert_eq!(asked.kind, FileDialogKind::Save);
    assert_eq!(ui.screen().did, ["saved c.txt"]);
    assert_eq!(ui.pending(), 0);

    let error = ui.choose_file(None).unwrap_err();
    assert!(error.contains("no file dialog"), "{error}");
}

#[test]
fn scripts_answer_dialogs_and_settle_says_one_is_waiting() {
    let mut ui = doc();
    let error = ui.run("press open\nsettle").unwrap_err();
    assert!(
        error.message.contains("file dialog is waiting"),
        "{error:?}"
    );
    ui.run("file cancel\npress save\nfile \"out/My note.txt\"")
        .unwrap();
    assert_eq!(ui.screen().did, ["saved out/My note.txt"]);
    let error = ui.run("file").unwrap_err();
    assert!(error.message.contains("file PATH"), "{error:?}");
}
