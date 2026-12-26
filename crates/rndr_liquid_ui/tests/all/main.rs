//! Every integration test in one binary: one link instead of one per file.

#[path = "../feeds.rs"]
mod feeds;
#[path = "../flow_owned.rs"]
mod flow_owned;
#[path = "../fuzz_gallery.rs"]
mod fuzz_gallery;
#[path = "../identity.rs"]
mod identity;
#[path = "../identity_resources.rs"]
mod identity_resources;
#[path = "../keyed_identity.rs"]
mod keyed_identity;
#[path = "../legacy_compatibility.rs"]
mod legacy_compatibility;
#[path = "../pending_settlement.rs"]
mod pending_settlement;
#[path = "../recycle.rs"]
mod recycle;
#[path = "../render.rs"]
mod render;
#[path = "../reset_remount.rs"]
mod reset_remount;
#[path = "../review_regressions.rs"]
mod review_regressions;
#[path = "../source_normalization.rs"]
mod source_normalization;
#[path = "../state.rs"]
mod state;
#[path = "../stream_cost.rs"]
mod stream_cost;
#[path = "../timer.rs"]
mod timer;
#[path = "../virtual_cost.rs"]
mod virtual_cost;
#[path = "../visual.rs"]
mod visual;
