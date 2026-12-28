//! What someone made, which is there in every scene they work on.
//!
//! A scene has all that was put away in it, so it can be given to others. What is put away
//! in any scene also goes into one file of their own, and the library shows both. That
//! file follows what is done in the scene, undoing included, and never loses anything that
//! wasn't thrown out.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rndr_motion::{Document, Edit, Kept, Project};

use crate::editor::Editor;
use crate::file;

/// The file, and what is in it.
#[derive(Default)]
pub(crate) struct Own {
    /// Without one, everything stays in its scene.
    path: Option<PathBuf>,
    all: Vec<Kept>,
    /// Those that the scene doesn't have.
    others: Vec<Kept>,
    /// What the scene had when that was last looked at.
    seen: Vec<Kept>,
    /// What was in the file before this scene did anything, by what it is called now.
    before: Vec<(String, Kept)>,
}

/// What happened to something in the scene.
enum Change {
    Added(Kept),
    Became(Kept, Kept),
    Gone(Kept),
}

impl Own {
    pub fn others(&self) -> &[Kept] {
        &self.others
    }

    /// Whether something has this name already, in the scene or elsewhere.
    pub fn has(&self, name: &str) -> bool {
        let mut names = self.all.iter().chain(&self.seen).map(|kept| &kept.name);
        names.any(|own| own == name)
    }

    /// The scene is another one now.
    fn turn_to(&mut self, scene: &[Kept]) {
        self.seen = scene.to_vec();
        self.before = self.all.iter().map(remembered).collect();
        self.sort_out();
    }

    /// The scene has `kept` from here on, which came from the file.
    pub fn brought(&mut self, kept: Kept) {
        self.seen.push(kept);
    }

    fn sort_out(&mut self) {
        let here: Vec<usize> = self
            .seen
            .iter()
            .filter_map(|kept| self.find(kept))
            .collect();
        let is_other = |(at, own): &(usize, &Kept)| {
            !here.contains(at) && !self.seen.iter().any(|kept| kept.name == own.name)
        };
        let others = self.all.iter().enumerate().filter(is_other);
        self.others = others.map(|(_, own)| own.clone()).collect();
    }

    /// Which one in the file is `kept`.
    fn find(&self, kept: &Kept) -> Option<usize> {
        let is_it = |own: &Kept| own.is_same(kept);
        let mut all = self.all.iter();
        let exact = all.position(|own| own.name == kept.name && is_it(own));
        exact.or_else(|| self.all.iter().position(is_it))
    }

    /// Have the file follow what the scene has `now`. What isn't there any more was only
    /// undone, unless it was `thrown` out.
    fn follow(&mut self, now: &[Kept], thrown: bool) -> Result<(), String> {
        let is_known = now.len() == self.seen.len()
            && now.iter().zip(&self.seen).all(|(now, was)| is_it(now, was));
        if is_known {
            return Ok(());
        }
        let was = std::mem::replace(&mut self.seen, now.to_vec());
        let done = match &self.path {
            Some(_) => self.change(changes(&was, now), thrown),
            None => Ok(()),
        };
        self.sort_out();
        done
    }

    fn change(&mut self, changes: Vec<Change>, thrown: bool) -> Result<(), String> {
        self.read()?;
        for change in changes {
            match change {
                Change::Added(kept) => {
                    let is_it = |own: &Kept| own.name == kept.name && own.is_same(&kept);
                    if !self.all.iter().any(is_it) {
                        self.all.push(kept);
                    }
                }
                Change::Became(was, now) => match self.find(&was) {
                    Some(at) => {
                        let name = &self.all[at].name;
                        let known = self.before.iter_mut().find(|(own, _)| own == name);
                        if was.name == now.name {
                            // It can have another name here than in the scene.
                            self.all[at] = now.called(name);
                        } else {
                            if let Some((own, _)) = known {
                                own.clone_from(&now.name);
                            }
                            self.all[at] = now;
                        }
                    }
                    None if self.find(&now).is_none() => self.all.push(now),
                    None => {}
                },
                Change::Gone(kept) => {
                    let Some(at) = self.find(&kept) else {
                        continue;
                    };
                    let name = &self.all[at].name;
                    let known = self.before.iter_mut().find(|(own, _)| own == name);
                    match known.filter(|_| !thrown) {
                        Some((own, before)) => {
                            own.clone_from(&before.name);
                            self.all[at] = before.clone();
                        }
                        None => {
                            self.all.remove(at);
                        }
                    }
                }
            }
        }
        self.write()
    }

    /// Put in what a scene from elsewhere has, now that it is their own.
    fn adopt(&mut self) -> Result<(), String> {
        if self.path.is_none() || self.seen.iter().all(|kept| self.is_there(kept)) {
            return Ok(());
        }
        self.read()?;
        for kept in self.seen.clone() {
            if !self.is_there(&kept) {
                self.all.push(kept);
            }
        }
        self.write()
    }

    fn is_there(&self, kept: &Kept) -> bool {
        let mut all = self.all.iter();
        all.any(|own| own.name == kept.name || own.is_same(kept))
    }

    /// Another window can have changed it.
    fn read(&mut self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let there = file::read(path)?;
        let all = there.map_or(Vec::new(), |own| own.kept().to_vec());
        for kept in &all {
            if !self.all.iter().any(|own| own.name == kept.name) {
                self.before.push(remembered(kept));
            }
        }
        self.all = all;
        Ok(())
    }

    fn write(&mut self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let keep = |kept: &Kept| Edit::Keep {
            name: kept.name.clone(),
            what: Arc::clone(kept.what()),
        };
        // A scene with nothing in it but these. Two with one name get a number here.
        let mut own = Project::new(Document::default());
        let all = Edit::All(self.all.iter().map(keep).collect());
        own.edit(all).map_err(|error| error.to_string())?;
        self.all = own.document().kept().to_vec();
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        file::write(path, own.document())
    }
}

fn remembered(kept: &Kept) -> (String, Kept) {
    (kept.name.clone(), kept.clone())
}

/// Nothing was done to it. Something else can still look the same.
fn is_it(a: &Kept, b: &Kept) -> bool {
    a.name == b.name && Arc::ptr_eq(a.what(), b.what())
}

fn changes(was: &[Kept], now: &[Kept]) -> Vec<Change> {
    if was.len() == now.len() {
        let pairs = was.iter().zip(now).filter(|(was, now)| !is_it(was, now));
        return pairs
            .map(|(was, now)| Change::Became(was.clone(), now.clone()))
            .collect();
    }
    let missing = |from: &[Kept], of: &[Kept]| -> Vec<Kept> {
        let is_missing = |kept: &&Kept| !from.iter().any(|other| is_it(kept, other));
        of.iter().filter(is_missing).cloned().collect()
    };
    let gone = missing(now, was).into_iter().map(Change::Gone);
    gone.chain(missing(was, now).into_iter().map(Change::Added))
        .collect()
}

impl Editor {
    /// Have what is made in any scene in the file at `path` too, to use it in all of them.
    /// Nothing else is to be in there. One that can't be read stays as it is.
    pub fn with_own_shapes(mut self, path: &Path) -> Self {
        self.shelf.own.path = Some(path.to_owned());
        if let Err(error) = self.shelf.own.read() {
            self.status = format!("Can't read My shapes: {error}");
        }
        self.meet_shapes();
        self
    }

    /// Where [`with_own_shapes`](Self::with_own_shapes) has them for whoever uses this
    /// computer, if there is a place for that.
    pub fn own_shapes_file() -> Option<PathBuf> {
        let settings = rndr_app::Preferences::for_app("rndr-motion").ok()?;
        Some(settings.path().with_file_name("my-shapes.json"))
    }

    /// The scene is another one now.
    pub(crate) fn meet_shapes(&mut self) {
        self.shelf.own.turn_to(self.project.document().kept());
    }

    /// What is in the library under My shapes: first what the scene has, and then the rest.
    pub(crate) fn my_shapes(&self) -> impl Iterator<Item = &Kept> + Clone {
        // What is being pulled into the view is only there once it is let go of.
        let scene = self.project.start().kept();
        scene.iter().chain(self.shelf.own.others())
    }

    /// Have the scene keep it too, if it doesn't yet.
    pub(crate) fn also_keep(&self, kept: &Kept) -> Option<Edit> {
        let mut scene = self.project.start().kept().iter();
        let is_there = scene.any(|own| is_it(own, kept));
        (!is_there).then(|| Edit::Keep {
            name: kept.name.clone(),
            what: Arc::clone(kept.what()),
        })
    }

    /// Take number `index` of [`my_shapes`](Self::my_shapes) out of the library.
    pub(crate) fn forget(&mut self, index: usize) {
        let Some(kept) = self.my_shapes().nth(index).cloned() else {
            return;
        };
        let count = self.document().kept().len();
        let at = match self.also_keep(&kept) {
            Some(keep) => {
                // So that undoing brings it back.
                self.edit(keep);
                self.follow_shapes(false);
                count
            }
            None => index,
        };
        self.edit(Edit::Forget(at));
        self.follow_shapes(true);
    }

    /// Have the file follow the scene.
    pub(crate) fn follow_shapes(&mut self, thrown: bool) {
        if self.project.is_dragging() {
            return;
        }
        let done = self
            .shelf
            .own
            .follow(self.project.document().kept(), thrown);
        self.tell_of_shapes(done);
    }

    /// The scene was saved, so what is in it is their own.
    pub(crate) fn adopt_shapes(&mut self) {
        let done = self.shelf.own.adopt();
        self.tell_of_shapes(done);
    }

    fn tell_of_shapes(&mut self, done: Result<(), String>) {
        if let Err(error) = done {
            self.status = format!("Only in this scene, as My shapes can't be saved: {error}");
        }
    }
}
