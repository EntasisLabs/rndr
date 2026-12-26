//! An icon button starts with its icon, which it doesn't take twice.
use rndr_kit::{view, View};

#[view]
fn bar() -> View<()> {
    Toolbar {
        twice: IconButton(Plus, label = "Add", icon = Search), //~ `icon` is already set
    }
}

fn main() {}
