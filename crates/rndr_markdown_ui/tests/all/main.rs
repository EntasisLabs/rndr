//! Every integration test in one binary: one link instead of one per file.

#[path = "../design_language.rs"]
mod design_language;
#[path = "../links.rs"]
mod links;
#[path = "../surface.rs"]
mod surface;
#[path = "../table_grid.rs"]
mod table_grid;
#[path = "../table_pixels.rs"]
mod table_pixels;
