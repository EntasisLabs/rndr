//! A closure that borrows. `Check(item.id)` holds the id instead.
use rndr_kit::{view, View};

enum Act {
    Check(u32, bool),
}
struct Item {
    id: u32,
}

#[view]
fn fine(item: &Item) -> View<Act> {
    Checkbox("Done", on_change = Check(item.id))
}

#[view]
fn borrows(item: &Item) -> View<Act> {
    Checkbox("Done", on_change = |on| Check(item.id, on)) //~ borrowed data escapes outside of function
}

fn main() {}
