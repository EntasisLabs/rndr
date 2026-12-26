//! Every integration test in one binary: one link instead of one per file.

#[path = "../a2_resolved_color.rs"]
mod a2_resolved_color;
#[path = "../arc_stroke.rs"]
mod arc_stroke;
#[path = "../blur.rs"]
mod blur;
#[path = "../clipped_paint.rs"]
mod clipped_paint;
#[path = "../compose.rs"]
mod compose;
#[path = "../decor.rs"]
mod decor;
#[path = "../drawn_text.rs"]
mod drawn_text;
#[path = "../editor.rs"]
mod editor;
#[path = "../effect_slot.rs"]
mod effect_slot;
#[path = "../frame_scale_cost.rs"]
mod frame_scale_cost;
#[path = "../frame_timing.rs"]
mod frame_timing;
#[path = "../fx.rs"]
mod fx;
#[path = "../glass_group.rs"]
mod glass_group;
#[path = "../interactive_scrollbar.rs"]
mod interactive_scrollbar;
#[path = "../live_cost.rs"]
mod live_cost;
#[path = "../live_frame.rs"]
mod live_frame;
#[path = "../painted_items.rs"]
mod painted_items;
#[path = "../pan_zoom.rs"]
mod pan_zoom;
#[path = "../perspective.rs"]
mod perspective;
#[path = "../scroll_indicator_review.rs"]
mod scroll_indicator_review;
#[path = "../slot.rs"]
mod slot;
#[path = "../source_presentation.rs"]
mod source_presentation;
#[path = "../structured_chrome.rs"]
mod structured_chrome;
#[path = "../structured_defaults.rs"]
mod structured_defaults;
#[path = "../subtree.rs"]
mod subtree;
#[path = "../text_marks.rs"]
mod text_marks;
#[path = "../uncolored_text.rs"]
mod uncolored_text;
#[path = "../wipe.rs"]
mod wipe;
