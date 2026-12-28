//! Every integration test in one binary: one link instead of one per file.

#[path = "../accordion.rs"]
mod accordion;

#[path = "../appearance.rs"]
mod appearance;

#[path = "../calendar.rs"]
mod calendar;

#[path = "../code.rs"]
mod code;

#[path = "../combo.rs"]
mod combo;

#[path = "../composer.rs"]
mod composer;

#[path = "../conversation.rs"]
mod conversation;

#[path = "../dialogs.rs"]
mod dialogs;

#[path = "../display.rs"]
mod display;

#[path = "../drop.rs"]
mod drop;

#[path = "../feedback.rs"]
mod feedback;

#[path = "../flip.rs"]
mod flip;

#[path = "../harness.rs"]
mod harness;

#[path = "../icons.rs"]
mod icons;

#[path = "../inputs.rs"]
mod inputs;

#[path = "../inspector.rs"]
mod inspector;

#[path = "../mount.rs"]
mod mount;

#[path = "../pickers.rs"]
mod pickers;

#[path = "../reorder.rs"]
mod reorder;

#[path = "../search.rs"]
mod search;

#[path = "../settings.rs"]
mod settings;

#[path = "../slider.rs"]
mod slider;

#[path = "../surfaces.rs"]
mod surfaces;

#[path = "../tokio.rs"]
mod tokio;

#[path = "../view.rs"]
mod view;

#[path = "../workspace.rs"]
mod workspace;

#[path = "../zoom.rs"]
mod zoom;
