//! Every integration test in one binary: one link instead of one per file.

#[path = "../diff_pixels.rs"]
mod diff_pixels;
#[path = "../editing_compatibility.rs"]
mod editing_compatibility;
#[path = "../interaction_pixels.rs"]
mod interaction_pixels;
#[path = "../tree_labels.rs"]
mod tree_labels;
