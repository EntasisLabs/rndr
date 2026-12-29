//! Following the file of a design, so that a change in it is there at once.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use rndr_motion::Play;

use super::super::{Hud, HudSpot, HudText};
use super::{HudDesign, HudTrouble};

/// How often to look.
const OFTEN: Duration = Duration::from_millis(400);

/// When a file was written, and how long it is.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let about = std::fs::metadata(path).ok()?;
    Some((about.modified().ok()?, about.len()))
}

/// A file that is looked at now and then.
#[derive(Clone, Debug)]
pub(crate) struct Followed {
    path: PathBuf,
    stamp: Stamp,
    looked: Instant,
}

impl Followed {
    /// It is as it was read just now.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self {
            stamp: stamp(&path),
            looked: Instant::now(),
            path,
        }
    }

    #[cfg(feature = "editor")]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether someone wrote it since it was last asked. One that is gone may only be on
    /// its way back.
    pub fn is_new(&mut self) -> bool {
        if self.looked.elapsed() < OFTEN {
            return false;
        }
        self.looked = Instant::now();
        let now = stamp(&self.path);
        let is_new = now.is_some() && now != self.stamp;
        if is_new {
            self.stamp = now;
        }
        is_new
    }
}

/// What a game shows by a file, which can be changed while it goes on.
pub(crate) struct Live {
    file: Followed,
    design: Option<HudDesign>,
    trouble: Option<HudTrouble>,
}

impl Live {
    pub fn new(path: &Path) -> Self {
        let mut live = Self {
            file: Followed::new(path),
            design: None,
            trouble: None,
        };
        live.open();
        live
    }

    /// With one that can't be read, the one before stays.
    fn open(&mut self) {
        match HudDesign::open(&self.file.path) {
            Ok(design) => (self.design, self.trouble) = (Some(design), None),
            Err(trouble) => {
                eprintln!("{}:\n{trouble}", self.file.path.display());
                self.trouble = Some(trouble);
            }
        }
    }

    pub fn show(&mut self, game: &Play, hud: &mut Hud) {
        if self.file.is_new() {
            self.open();
        }
        match &self.design {
            Some(design) => hud.design(design, game),
            None => hud.usual(game),
        };
        if let Some(trouble) = &self.trouble {
            let said = trouble.to_string();
            let line = said.lines().next().unwrap_or_default();
            let line: String = line.chars().take(110).collect();
            let words = HudText::new(line).small_font().size(18.0).plate();
            hud.put(HudSpot::Middle, words);
        }
    }
}
