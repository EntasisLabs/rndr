//! HUDs to start from, which are examples for whoever writes one, too.

use super::HudDesign;
use crate::starts::Start;

/// A HUD to start from.
pub(crate) struct Ready {
    /// What people call it.
    pub name: &'static str,
    text: &'static str,
    /// What to show it over.
    pub scene: Start,
}

macro_rules! ready {
    ($name:literal, $file:literal, $scene:ident) => {
        Ready {
            name: $name,
            text: include_str!(concat!("../../../huds/", $file, ".hud.json")),
            scene: Start::$scene,
        }
    };
}

pub(crate) const READY: [Ready; 6] = [
    ready!("Fight", "fight", Brawl),
    ready!("Shooter", "shooter", Brawl),
    ready!("Adventure", "adventure", Adventure),
    ready!("Race", "race", Adventure),
    ready!("Farm", "farm", Adventure),
    ready!("Story", "story", Adventure),
];

impl Ready {
    #[cfg(test)]
    pub fn text(&self) -> &str {
        self.text
    }

    pub fn design(&self) -> HudDesign {
        // They are read in a test.
        HudDesign::from_json(self.text).unwrap_or_default()
    }
}

/// Look at the file of a HUD from the command line, for whoever writes one: say what is
/// wrong with it and what a game has to give it, or with `picture` make a picture of it.
/// Whether it is right.
pub fn look_at_hud(path: &std::path::Path, picture: Option<&std::path::Path>) -> bool {
    let design = match HudDesign::open(path) {
        Ok(design) => design,
        Err(trouble) => {
            eprintln!("{}:\n{trouble}", path.display());
            return false;
        }
    };
    println!("{} is right: {} parts", path.display(), design.parts.len());
    let needs = design.needs();
    if !needs.is_empty() {
        println!("The game gives it: {}", needs.join(", "));
    }
    let untried = needs
        .iter()
        .filter(|name| !design.tries.iter().any(|(given, _)| given == *name));
    let untried: Vec<&str> = untried.map(String::as_str).collect();
    if !untried.is_empty() {
        println!("Not in its \"try\": {}", untried.join(", "));
    }
    let Some(picture) = picture else {
        return true;
    };
    let scene = READY.iter().find(|ready| {
        let name = path.file_name().map(|name| name.to_string_lossy());
        name.is_some_and(|name| name.to_lowercase().starts_with(&ready.name.to_lowercase()))
    });
    let scene = scene.map_or(Start::Brawl, |ready| ready.scene);
    let editor = scene.editor();
    let player = crate::Player::new("HUD", editor.document(), editor.cast()).try_out(design);
    let mut played = player.rehearse();
    // Everything has come in, and nobody was hit yet.
    played.wait(1.2);
    match played.picture(picture) {
        Ok(()) => {
            println!("Its picture is {}", picture.display());
            true
        }
        Err(trouble) => {
            eprintln!("{}: {trouble}", picture.display());
            false
        }
    }
}
