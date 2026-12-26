//! Every integration test in one binary: one link instead of one per file.

#[path = "../liquid.rs"]
mod liquid;
#[path = "../model.rs"]
mod model;
#[path = "../paint.rs"]
mod paint;
#[path = "../scene.rs"]
mod scene;
