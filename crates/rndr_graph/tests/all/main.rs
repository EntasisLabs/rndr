//! Every integration test in one binary: one link instead of one per file.

#[path = "../access.rs"]
mod access;
#[path = "../layout.rs"]
mod layout;
#[path = "../scene.rs"]
mod scene;
#[path = "../view.rs"]
mod view;
