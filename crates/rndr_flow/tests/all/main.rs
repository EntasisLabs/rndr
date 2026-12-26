//! Every integration test in one binary: one link instead of one per file.
//
// Four test files each include `rndr_render/src/close.rs` as their own `runner`
// module, as they did as separate binaries; one copy per file keeps their test
// sets unchanged.
#![allow(clippy::duplicate_mod)]

#[path = "../f5_support/mod.rs"]
mod f5_support;

#[path = "../f4.rs"]
mod f4;
#[path = "../f4_corrections.rs"]
mod f4_corrections;
#[path = "../f4_discarded_output.rs"]
mod f4_discarded_output;
#[path = "../f4_native_task.rs"]
mod f4_native_task;
#[path = "../f4_output_branches.rs"]
mod f4_output_branches;
#[path = "../f4_producers.rs"]
mod f4_producers;
#[path = "../f4_receipts.rs"]
mod f4_receipts;
#[path = "../f4_source.rs"]
mod f4_source;
#[path = "../f4_start_panic.rs"]
mod f4_start_panic;
#[path = "../f4_terminal_order.rs"]
mod f4_terminal_order;
#[path = "../f4_timer_drop.rs"]
mod f4_timer_drop;
#[path = "../f4_timer_entity.rs"]
mod f4_timer_entity;
#[path = "../f5.rs"]
mod f5;
#[path = "../f5_admission.rs"]
mod f5_admission;
#[path = "../f5_correction_matrix.rs"]
mod f5_correction_matrix;
#[path = "../f5_correction_pending.rs"]
mod f5_correction_pending;
#[path = "../f5_corrections.rs"]
mod f5_corrections;
#[path = "../f5_cycles.rs"]
mod f5_cycles;
#[path = "../f5_native.rs"]
mod f5_native;
#[path = "../f5_quit_save.rs"]
mod f5_quit_save;
#[path = "../f5_saves.rs"]
mod f5_saves;
#[path = "../f5_session_boundary.rs"]
mod f5_session_boundary;
#[path = "../f5_shared_ime.rs"]
mod f5_shared_ime;
#[path = "../f5_windows.rs"]
mod f5_windows;
#[path = "../reviewer_probes.rs"]
mod reviewer_probes;
