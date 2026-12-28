//! Every integration test in one binary: one link instead of one per file.

#[path = "../bindings.rs"]
mod bindings;
#[path = "../clipboard.rs"]
mod clipboard;
#[path = "../geometry.rs"]
mod geometry;
#[path = "../pages.rs"]
mod pages;
#[path = "../schema.rs"]
mod schema;
#[path = "../store.rs"]
mod store;
