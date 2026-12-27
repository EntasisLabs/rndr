//! A game made in the motion editor, in a browser.
//!
//! `build.sh` puts all that it needs in a folder, for any web server. See the
//! README.
#![cfg(target_arch = "wasm32")]

mod libc;

use rndr_motion_ui::Player;
use wasm_bindgen::prelude::wasm_bindgen;

/// Play the game in a file with this `text`, on the canvas of the page.
#[wasm_bindgen]
pub fn play(title: String, text: String) {
    console_error_panic_hook::set_once();
    Player::read(title, Ok(text)).shell().run();
}
