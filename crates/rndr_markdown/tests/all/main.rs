//! Every integration test in one binary: one link instead of one per file.

#[path = "../edit.rs"]
mod edit;
#[path = "../extensions.rs"]
mod extensions;
#[path = "../fuzz.rs"]
mod fuzz;
#[path = "../journal.rs"]
mod journal;
#[path = "../liquid_body.rs"]
mod liquid_body;
#[path = "../lossless.rs"]
mod lossless;
#[path = "../marks.rs"]
mod marks;
#[path = "../session.rs"]
mod session;
#[path = "../table.rs"]
mod table;
