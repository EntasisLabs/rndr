//! Every integration test in one binary: one link instead of one per file.

#[path = "../chrome.rs"]
mod chrome;
#[path = "../editor.rs"]
mod editor;
#[path = "../minimap.rs"]
mod minimap;
#[path = "../paint.rs"]
mod paint;
#[path = "../pan_zoom.rs"]
mod pan_zoom;
#[path = "../panels.rs"]
mod panels;
#[path = "../session.rs"]
mod session;
#[path = "../view.rs"]
mod view;
