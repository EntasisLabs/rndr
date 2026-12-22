//! `prop: value` in parentheses isn't Rust, so the compiler stops there.
use rndr_kit::{view, View};

enum Act {
    Save,
}

#[view]
fn colon() -> View<Act> {
    Button("Save", on_press: Save) //~ found `:` //~ expected `,`
}

fn main() {}
