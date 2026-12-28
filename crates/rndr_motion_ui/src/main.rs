//! `cargo run --release -p rndr_motion_ui -- [FILE] [MODEL.glb|fbx|vrm] [SOUND.wav|mp3|m4a]`.
//! Run with `--help` to drive the editor without a window.
//! Without a scene it shows what to start from.
//! A copy of it with a game is that game.
use rndr_motion_ui::{Editor, Player};

fn main() {
    if let Some(player) = Player::here() {
        return player.shell().run();
    }
    let files = |ends: &'static [&str]| {
        let mut all = std::env::args().skip(1);
        all.find(|a| ends.iter().any(|end| a.to_lowercase().ends_with(end)))
    };
    let mut editor = match files(&[".json"]) {
        Some(path) => Editor::open(path.as_ref()).unwrap_or_else(|error| {
            eprintln!("can't open `{path}`: {error}");
            std::process::exit(1);
        }),
        None => Editor::welcome(),
    };
    // A script has only what it is given.
    if !std::env::args().skip(1).any(|arg| arg.starts_with("--")) {
        if let Some(path) = Editor::own_shapes_file() {
            editor = editor.with_own_shapes(&path);
        }
    }
    if let Some(path) = files(&[".glb", ".fbx", ".gltf", ".vrm"]) {
        editor.import(path.as_ref());
    }
    if let Some(path) = files(&[".wav", ".mp3", ".m4a", ".aac"]) {
        editor.add_sound(path.as_ref());
    }
    rndr_motion_ui::shell(editor).run();
}
