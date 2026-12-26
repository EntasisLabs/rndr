//! An icon button's first value is an `Icon` variant, not its label.
use rndr_kit::{view, View};

#[view]
fn bar() -> View<()> {
    Toolbar {
        text: IconButton("Add", label = "Add"), //~ mismatched types
        typo: IconButton(Plsu, label = "Add"), //~ named `Plsu` found for enum `Icon`
    }
}

fn main() {}
