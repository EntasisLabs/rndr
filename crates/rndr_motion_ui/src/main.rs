//! `cargo run -p rndr_motion_ui -- [FILE]`. Run with `--help` to drive the
//! editor without a window.
use rndr_motion_ui::Editor;

fn main() {
    let file = std::env::args().skip(1).find(|a| a.ends_with(".json"));
    let editor = match file {
        Some(path) => Editor::open(path.as_ref()).unwrap_or_else(|error| {
            eprintln!("can't open `{path}`: {error}");
            std::process::exit(1);
        }),
        None => Editor::default(),
    };
    rndr_motion_ui::shell(editor).run();
}
