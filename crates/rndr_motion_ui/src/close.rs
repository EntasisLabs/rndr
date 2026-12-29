//! Asks about unsaved changes before the window closes.
//!
//! The window asks a [`CloseGuard`] before it goes, for its button and for
//! quit alike. The question is a modal dialog, so while it shows nothing can
//! reach the document but its answers.

use std::path::Path;

use rndr_core::{
    request_focus, AccessMark, AccessRole, App, CloseGuard, CloseState, Entity, Focus,
    LivePoliteness, LiveRegion, Schedule, World,
};
use rndr_kit::{view, Cx, UiConsumer, View};
use rndr_ui::{Dialog, OverlayHandle};

use crate::editor::{Act, Editor};
use crate::style;

const ASK: &str = "Save changes before closing?";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Save,
    Discard,
    Cancel,
}

/// What the dialog shows, and the answer until [`settle`] takes it.
#[derive(Default)]
struct Question {
    about: String,
    error: Option<String>,
    answer: Option<Answer>,
}

impl UiConsumer for Question {
    type Action = Answer;

    #[view]
    fn view(&self) -> View<Answer> {
        Column {
            gap: style::PANEL,
            instant: true,
            ask: Text(ASK, role = Title),
            about: Text(&self.about, role = Secondary),
            error: if let Some(error) = &self.error {
                Text(error, role = Label)
            },
            answers: Row {
                gap: style::BAR,
                align: Center,
                save: Button("Save", variant = Primary, on_press = Save),
                discard: Button("Don't save", on_press = Discard),
                cancel: Button("Cancel", variant = Quiet, on_press = Cancel),
            },
        }
    }

    fn handle(&mut self, answer: Answer, _: &mut Cx<Self>) {
        self.answer = Some(answer);
    }
}

struct Closing {
    dialog: OverlayHandle,
    /// Stays set after an answer that closes, so nothing can change before the
    /// window goes.
    asking: bool,
    /// The scene has no file yet, and a place for one was asked for.
    waiting: bool,
    /// Where typing goes on after Cancel.
    focus: Option<Entity>,
}

/// Guard the window that `app` runs in.
pub fn install(app: &mut App) {
    let world = app.world_mut();
    let Some(editor) = rndr_kit::entity::<Editor>(world, "") else {
        return;
    };
    let Ok(dialog) = Dialog::new(world, editor, ASK) else {
        return;
    };
    if world.resource::<CloseGuard>().is_none() {
        world.insert_resource(CloseGuard::default());
    }
    world.insert_local(Closing {
        dialog,
        asking: false,
        waiting: false,
        focus: None,
    });
    rndr_kit::mount(app, dialog.root, Question::default());
    app.add_system(Schedule::Update, settle);
}

/// Whether the question is on screen.
pub fn is_asking(world: &World) -> bool {
    world.local::<Closing>().is_some_and(|c| c.asking)
}

/// Move a request to close along, once a frame.
fn settle(world: &mut World) {
    let Some(closing) = world.local::<Closing>() else {
        return;
    };
    let (dialog, asking, waiting) = (closing.dialog, closing.asking, closing.waiting);
    let state = world.resource::<CloseGuard>().map(|g| g.state().clone());
    let Some(state) = state else {
        return;
    };
    if asking {
        let answered = rndr_kit::screen(world).is_some_and(|q: &Question| q.answer.is_some());
        let answer = answered
            .then(|| rndr_kit::update(world, |q: &mut Question| q.answer.take()))
            .and_then(Option::flatten);
        // Escape hides the dialog by itself. Another window can call the
        // close off too.
        if state == CloseState::Idle || answer == Some(Answer::Cancel) || !dialog.is_open(world) {
            return go_back(world);
        }
        let CloseState::Pending(request) = state else {
            return;
        };
        if waiting {
            let editor = rndr_kit::screen::<Editor>(world);
            let Some(editor) = editor.filter(|editor| editor.wanted.is_none()) else {
                return;
            };
            let (unsaved, error) = (editor.is_unsaved(), editor.status.clone());
            wait(world, false);
            if !unsaved {
                return guard(world, |g| g.complete(request, Ok(())));
            }
            if !error.is_empty() {
                show_error(world, error);
            }
        }
        match answer {
            Some(Answer::Save) => {
                match rndr_kit::update(world, Editor::save_all).unwrap_or(Ok(true)) {
                    Ok(true) => guard(world, |g| g.complete(request, Ok(()))),
                    Ok(false) => wait(world, true),
                    Err(error) => show_error(world, error),
                }
            }
            Some(Answer::Discard) => guard(world, |g| {
                g.complete(request, Err("not saved".into()));
                g.discard(request)
            }),
            _ => {}
        }
        return;
    }
    if state == CloseState::Idle {
        return;
    }
    // A drag still held would go on changing things behind the question.
    let unsaved = rndr_kit::update(world, |editor: &mut Editor| {
        editor.finish_drag();
        editor.is_unsaved()
    });
    if unsaved == Some(true) {
        // Another window can hold up the close after this one agreed to it.
        if let CloseState::Ready(_) = state {
            guard(world, |g| g.invalidate());
        }
        ask(world, dialog);
    } else if let CloseState::Pending(request) = state {
        guard(world, |g| g.complete(request, Ok(())));
    }
}

fn wait(world: &mut World, waiting: bool) {
    if let Some(closing) = world.local_mut::<Closing>() {
        closing.waiting = waiting;
    }
}

fn guard<R>(world: &mut World, change: impl FnOnce(&mut CloseGuard) -> R) {
    if let Some(guard) = world.resource_mut::<CloseGuard>() {
        change(guard);
    }
}

fn ask(world: &mut World, dialog: OverlayHandle) {
    let about = rndr_kit::screen(world).map(Editor::unsaved_file);
    rndr_kit::update(world, |question: &mut Question| {
        *question = Question {
            about: about.unwrap_or_default(),
            ..Question::default()
        };
    });
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    let save = rndr_kit::entity::<Question>(world, "answers/save");
    if dialog.open(world, save).is_err() {
        // Better a window that stays than lost work.
        return guard(world, CloseGuard::cancel);
    }
    if let Some(closing) = world.local_mut::<Closing>() {
        closing.asking = true;
        closing.focus = focus;
    }
}

fn show_error(world: &mut World, error: String) {
    rndr_kit::update(world, |q: &mut Question| q.error = Some(error));
    if let Some(shown) = rndr_kit::entity::<Question>(world, "error") {
        // Focus stays on the button, so a screen reader has to be told.
        world.insert(shown, AccessMark(AccessRole::Status));
        world.insert(shown, LiveRegion(LivePoliteness::Assertive));
    }
}

/// Keep the window, and carry on where the question came up.
fn go_back(world: &mut World) {
    guard(world, CloseGuard::cancel);
    let Some(closing) = world.local_mut::<Closing>() else {
        return;
    };
    (closing.asking, closing.waiting) = (false, false);
    let (dialog, focus) = (closing.dialog, closing.focus.take());
    // Fails only when the dialog is gone, and then there is nothing to hide.
    let _ = dialog.close(world);
    if !focus.is_some_and(|entity| request_focus(world, entity)) {
        world.insert_resource(Focus { entity: None });
    }
}

impl Editor {
    /// Whether closing now would lose something, such as text still in a field. Who
    /// chooses what to start with gave up what was there.
    fn is_unsaved(&self) -> bool {
        self.has_changed_hud() || !self.starting && (self.is_changed() || self.is_typing())
    }

    /// What there is to save, and where it would go.
    fn unsaved_file(&self) -> String {
        let told = |what: &str, path: Option<&Path>| match path {
            Some(path) => format!("The changes to {} aren't saved.", path.display()),
            None => format!("This {what} has no file yet. Save asks where to put it."),
        };
        let alone = self.huds.as_ref().filter(|maker| maker.is_alone());
        let hud = alone.filter(|maker| maker.is_changed());
        let hud = hud.map(|maker| told("HUD", maker.path()));
        if hud.is_some() && (self.starting || !self.is_changed()) {
            return hud.unwrap_or_default();
        }
        let scene = told("scene", self.path.as_deref());
        hud.into_iter().chain([scene]).collect::<Vec<_>>().join(" ")
    }

    /// Accept what is being typed and write the file. `false` when a place for it was
    /// asked for first.
    fn save_all(&mut self) -> Result<bool, String> {
        if let Some((field, text)) = self.draft.clone() {
            self.act(Act::Submit(field, text));
            // Saving on would drop text that doesn't fit its field.
            if self.is_typing() {
                return Err(format!("Can't save what is being typed: {}", self.status));
            }
        }
        // A HUD that isn't in the scene is saved by itself, and then there is the scene.
        if self.has_changed_hud() {
            self.act(Act::Save);
            if self.wanted.is_some() {
                return Ok(false);
            }
            if self.has_changed_hud() {
                return Err(self.status.clone());
            }
        }
        if !self.starting && self.is_changed() {
            self.save();
            if self.wanted.is_some() {
                return Ok(false);
            }
            if self.is_changed() {
                return Err(self.status.clone());
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use rndr_core::{access_tree, try_activate, ActivationResult};
    use rndr_kit::Harness;

    use super::*;

    type Ui = Harness<Editor>;

    /// A new empty folder, gone after the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("rndr-motion-close-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open(path: &Path) -> Ui {
        let editor = Editor::open(path).unwrap();
        let mut ui = Harness::build(editor, (1240.0, 780.0), |_| {});
        crate::install(ui.app());
        ui.frame();
        ui
    }

    /// What the window does for its button and for quit.
    fn add_cube(ui: &mut Ui) {
        let library = "middle/scene/library/all";
        ui.press(&format!("{library}/sections/section/Shapes"))
            .unwrap();
        ui.press(&format!("{library}/rows/0/thing/Cube/tile/add"))
            .unwrap();
    }

    fn close(ui: &mut Ui) {
        guard(ui.app().world_mut(), CloseGuard::request);
        ui.frame();
    }

    fn closes(ui: &mut Ui) -> bool {
        let guard = ui.app().world().resource::<CloseGuard>().unwrap();
        matches!(guard.state(), CloseState::Ready(_))
    }

    fn stays(ui: &mut Ui) -> bool {
        let world = ui.app().world();
        let idle = *world.resource::<CloseGuard>().unwrap().state() == CloseState::Idle;
        idle && !is_asking(world)
    }

    fn asks(ui: &mut Ui) -> bool {
        is_asking(ui.app().world()) && !closes(ui)
    }

    fn answer(ui: &mut Ui, name: &str) {
        let world = ui.app().world_mut();
        let button = rndr_kit::entity::<Question>(world, &format!("answers/{name}")).unwrap();
        assert_eq!(try_activate(world, button), ActivationResult::Accepted);
        ui.frame();
    }

    fn objects(ui: &Ui) -> usize {
        ui.screen().document().objects().len()
    }

    fn saved(path: &Path) -> usize {
        Editor::open(path).unwrap().document().objects().len()
    }

    #[test]
    fn nothing_unsaved_closes_at_once() {
        let folder = Folder::new("clean");
        let mut ui = open(&folder.0.join("a.json"));
        close(&mut ui);
        assert!(closes(&mut ui) && !is_asking(ui.app().world()));
        // Something else held the close up, and work went on.
        add_cube(&mut ui);
        assert!(asks(&mut ui));
    }

    #[test]
    fn save_writes_the_file_and_closes() {
        let folder = Folder::new("save");
        let path = folder.0.join("a.json");
        let mut ui = open(&path);
        add_cube(&mut ui);
        close(&mut ui);
        assert!(asks(&mut ui) && !path.exists());
        answer(&mut ui, "save");
        assert!(closes(&mut ui));
        assert_eq!(saved(&path), 2);
    }

    #[test]
    fn a_hud_and_the_scene_behind_it_are_both_saved() {
        let folder = Folder::new("hud");
        let [scene, hud] = ["a.json", "a.hud.json"].map(|name| folder.0.join(name));
        std::fs::write(&hud, r#"{"parts":[{"part":"hits"}]}"#).unwrap();
        let mut ui = open(&scene);
        add_cube(&mut ui);
        let world = ui.app().world_mut();
        rndr_kit::update(world, |editor: &mut Editor| editor.open_hud(&hud));
        ui.frame();
        ui.press("middle/side/all/add/group/Fights/rows/0/card/hero/one/add")
            .unwrap();
        close(&mut ui);
        let about = rndr_kit::screen(ui.app().world()).map(|q: &Question| q.about.clone());
        let about = about.unwrap();
        assert!(about.contains("a.hud.json") && about.contains("a.json"));
        answer(&mut ui, "save");
        assert!(closes(&mut ui));
        assert_eq!(saved(&scene), 2);
        let kept = std::fs::read_to_string(&hud).unwrap();
        assert!(kept.contains("hero"));
    }

    #[test]
    fn a_scene_without_a_file_asks_for_a_place_first() {
        use rndr_core::{send, take_file_dialog, FileChosen};
        let folder = Folder::new("place");
        let path = folder.0.join("a.json");
        let mut ui = Harness::build(Editor::default(), (1240.0, 780.0), |_| {});
        crate::install(ui.app());
        ui.frame();
        add_cube(&mut ui);
        close(&mut ui);
        for place in [None, Some(path.clone())] {
            answer(&mut ui, "save");
            ui.frame();
            assert!(take_file_dialog(ui.app().world_mut()).is_some());
            assert!(asks(&mut ui), "not before there is one");
            let called_off = place.is_none();
            send(ui.app().world_mut(), FileChosen { path: place });
            ui.frame();
            ui.frame();
            assert_eq!(asks(&mut ui), called_off);
        }
        assert!(closes(&mut ui));
        assert_eq!(saved(&path), 2);
    }

    #[test]
    fn dont_save_closes_and_leaves_the_file_alone() {
        let folder = Folder::new("discard");
        let path = folder.0.join("a.json");
        let mut ui = open(&path);
        add_cube(&mut ui);
        close(&mut ui);
        answer(&mut ui, "discard");
        assert!(closes(&mut ui) && !path.exists());
        ui.frame();
        assert!(closes(&mut ui), "it asks only once");
    }

    #[test]
    fn what_was_given_up_for_a_new_scene_isnt_asked_about_again() {
        let folder = Folder::new("given-up");
        let path = folder.0.join("a.json");
        let mut ui = open(&path);
        add_cube(&mut ui);
        ui.press("toolbar/file/new").unwrap();
        ui.press("leaving/discard").unwrap();
        close(&mut ui);
        assert!(closes(&mut ui) && !path.exists());
    }

    #[test]
    fn cancel_and_escape_go_back_to_what_was_being_typed() {
        let folder = Folder::new("cancel");
        let mut ui = open(&folder.0.join("a.json"));
        let name = "middle/inspector/object/name";
        ui.type_text(name, " two").unwrap();
        for by_key in [false, true] {
            close(&mut ui);
            assert!(asks(&mut ui), "text in a field counts");
            if by_key {
                ui.key("escape").unwrap();
            } else {
                answer(&mut ui, "cancel");
            }
            assert!(stays(&mut ui));
            let world = ui.app().world();
            let field = rndr_kit::entity::<Editor>(world, name);
            assert_eq!(world.resource::<Focus>().unwrap().entity, field);
            assert!(ui.screen().is_typing());
        }
        ui.key("enter").unwrap();
        assert_eq!(ui.screen().document().objects()[0].name, "Cube two");
    }

    #[test]
    fn a_failed_save_stays_and_says_why() {
        let folder = Folder::new("fail");
        let inside = folder.0.join("missing");
        let path = inside.join("a.json");
        let mut ui = open(&path);
        add_cube(&mut ui);
        close(&mut ui);
        answer(&mut ui, "save");
        assert!(asks(&mut ui));
        let question = rndr_kit::screen::<Question>(ui.app().world()).unwrap();
        assert!(question.error.as_ref().unwrap().starts_with("Can't save: "));
        close(&mut ui);
        assert!(asks(&mut ui) && objects(&ui) == 2);
        std::fs::create_dir(&inside).unwrap();
        answer(&mut ui, "save");
        assert!(closes(&mut ui));
        assert_eq!(saved(&path), 2);
    }

    #[test]
    fn saving_accepts_what_is_typed_or_says_it_does_not_fit() {
        let folder = Folder::new("typed");
        let path = folder.0.join("a.json");
        let mut ui = open(&path);
        let x = "middle/inspector/property/Position/set/axes/axis/X/value";
        ui.type_text(x, "oops").unwrap();
        close(&mut ui);
        answer(&mut ui, "save");
        assert!(asks(&mut ui) && !path.exists());
        answer(&mut ui, "cancel");
        assert!(ui.screen().is_typing());
        ui.key("mod+a").unwrap();
        ui.type_text(x, "1.5").unwrap();
        close(&mut ui);
        answer(&mut ui, "save");
        assert!(closes(&mut ui));
        let editor = Editor::open(&path).unwrap();
        assert_eq!(editor.document().objects()[0].position.at(0.0).x, 1.5);
    }

    #[test]
    fn closing_again_while_asking_keeps_asking() {
        let folder = Folder::new("twice");
        let path = folder.0.join("a.json");
        let mut ui = open(&path);
        add_cube(&mut ui);
        close(&mut ui);
        close(&mut ui);
        assert!(asks(&mut ui) && !path.exists() && objects(&ui) == 2);
        answer(&mut ui, "cancel");
        assert!(stays(&mut ui));
        close(&mut ui);
        assert!(asks(&mut ui));
    }

    #[test]
    fn nothing_reaches_the_document_while_asking() {
        let folder = Folder::new("modal");
        let path = folder.0.join("a.json");
        let mut ui = open(&path);
        add_cube(&mut ui);
        ui.press("toolbar/work/animate").unwrap();
        close(&mut ui);
        for key in ["mod+z", "delete", "k", "mod+s"] {
            ui.key(key).unwrap();
        }
        assert!(ui.press("toolbar/undo").is_err());
        ui.drag_on("timeline", &[[400.0, 40.0]]).unwrap();
        assert!(asks(&mut ui) && !path.exists());
        assert_eq!((objects(&ui), ui.screen().on_frame()), (2, 0));
        assert!(ui.screen().document().objects()[1]
            .position
            .keys()
            .is_empty());
    }

    #[test]
    fn it_is_a_named_dialog_that_the_keyboard_can_answer() {
        let folder = Folder::new("keys");
        let path = folder.0.join("a.json");
        let mut ui = open(&path);
        add_cube(&mut ui);
        close(&mut ui);
        let tree = access_tree(ui.app().world());
        let dialog = tree.nodes.iter().find(|n| n.role == AccessRole::Dialog);
        assert_eq!(dialog.unwrap().name, ASK);
        for name in ["Save", "Don't save", "Cancel"] {
            assert!(tree.nodes.iter().any(|n| n.name == name), "{name}");
        }
        // Starts on Save, and goes round.
        for key in ["tab", "tab", "tab", "tab", "enter"] {
            ui.key(key).unwrap();
        }
        ui.frame();
        assert!(closes(&mut ui) && !path.exists(), "Enter on Don't save");
    }
}
