//! Every integration test in one binary: one link instead of one per file.

#[path = "../a1_cancellation_edges.rs"]
mod a1_cancellation_edges;
#[path = "../a1_hotkey_ownership.rs"]
mod a1_hotkey_ownership;
#[path = "../a1_interaction.rs"]
mod a1_interaction;
#[path = "../a1_lifecycle.rs"]
mod a1_lifecycle;
#[path = "../a1_logical_only.rs"]
mod a1_logical_only;
#[path = "../a1_relation_lifecycle.rs"]
mod a1_relation_lifecycle;
#[path = "../a1_reproductions.rs"]
mod a1_reproductions;
#[path = "../a1_review_corrections.rs"]
mod a1_review_corrections;
#[path = "../a1_wrapped_hug.rs"]
mod a1_wrapped_hug;
#[path = "../a2_core_contracts.rs"]
mod a2_core_contracts;
#[path = "../a2_nested_focus.rs"]
mod a2_nested_focus;
#[path = "../access_overlay.rs"]
mod access_overlay;
#[path = "../access_text.rs"]
mod access_text;
#[path = "../actions.rs"]
mod actions;
#[path = "../app_menu.rs"]
mod app_menu;
#[path = "../blur_motion.rs"]
mod blur_motion;
#[path = "../body.rs"]
mod body;
#[path = "../buffer_storage.rs"]
mod buffer_storage;
#[path = "../button.rs"]
mod button;
#[path = "../caret.rs"]
mod caret;
#[path = "../caret_blink.rs"]
mod caret_blink;
#[path = "../click_caret.rs"]
mod click_caret;
#[path = "../clipboard.rs"]
mod clipboard;
#[path = "../close_freeze.rs"]
mod close_freeze;
#[path = "../complex_script_ime.rs"]
mod complex_script_ime;
#[path = "../compose.rs"]
mod compose;
#[path = "../decorations.rs"]
mod decorations;
#[path = "../desktop_exit.rs"]
mod desktop_exit;
#[path = "../ecs.rs"]
mod ecs;
#[path = "../edit.rs"]
mod edit;
#[path = "../editing_compatibility.rs"]
mod editing_compatibility;
#[path = "../editor.rs"]
mod editor;
#[path = "../editor_drag.rs"]
mod editor_drag;
#[path = "../editor_eof.rs"]
mod editor_eof;
#[path = "../editor_incremental.rs"]
mod editor_incremental;
#[path = "../editor_navigation.rs"]
mod editor_navigation;
#[path = "../editor_page.rs"]
mod editor_page;
#[path = "../editor_scale_cost.rs"]
mod editor_scale_cost;
#[path = "../editor_scale_unique.rs"]
mod editor_scale_unique;
#[path = "../feed.rs"]
mod feed;
#[path = "../field.rs"]
mod field;
#[path = "../field_form_chronology.rs"]
mod field_form_chronology;
#[path = "../file_drop.rs"]
mod file_drop;
#[path = "../flex_layout.rs"]
mod flex_layout;
#[path = "../focus.rs"]
mod focus;
#[path = "../font.rs"]
mod font;
#[path = "../frame_surface.rs"]
mod frame_surface;
#[path = "../fs.rs"]
mod fs;
#[path = "../grid_sticky.rs"]
mod grid_sticky;
#[path = "../hidden_text.rs"]
mod hidden_text;
#[path = "../hotkey.rs"]
mod hotkey;
#[path = "../icons.rs"]
mod icons;
#[path = "../ime.rs"]
mod ime;
#[path = "../input_platform.rs"]
mod input_platform;
#[path = "../keyboard.rs"]
mod keyboard;
#[path = "../layout.rs"]
mod layout;
#[path = "../lifecycle.rs"]
mod lifecycle;
#[path = "../list.rs"]
mod list;
#[path = "../live.rs"]
mod live;
#[path = "../live_text.rs"]
mod live_text;
#[path = "../markdown.rs"]
mod markdown;
#[path = "../markdown_scroll_request.rs"]
mod markdown_scroll_request;
#[path = "../markdown_virtual_cost.rs"]
mod markdown_virtual_cost;
#[path = "../mono.rs"]
mod mono;
#[path = "../motion.rs"]
mod motion;
#[path = "../motion_depth.rs"]
mod motion_depth;
#[path = "../motion_traces.rs"]
mod motion_traces;
#[path = "../os_basics.rs"]
mod os_basics;
#[path = "../overlay.rs"]
mod overlay;
#[path = "../pane.rs"]
mod pane;
#[path = "../physics.rs"]
mod physics;
#[path = "../pointers.rs"]
mod pointers;
#[path = "../popup_placement.rs"]
mod popup_placement;
#[path = "../projection_contract.rs"]
mod projection_contract;
#[path = "../projection_custody.rs"]
mod projection_custody;
#[path = "../prompt.rs"]
mod prompt;
#[path = "../runtime.rs"]
mod runtime;
#[path = "../scroll_motion.rs"]
mod scroll_motion;
#[path = "../scrollbar.rs"]
mod scrollbar;
#[path = "../scrollbar_ownership.rs"]
mod scrollbar_ownership;
#[path = "../secondary.rs"]
mod secondary;
#[path = "../secure_field.rs"]
mod secure_field;
#[path = "../selectable.rs"]
mod selectable;
#[path = "../sequence.rs"]
mod sequence;
#[path = "../shape_labels.rs"]
mod shape_labels;
#[path = "../source_edit.rs"]
mod source_edit;
#[path = "../source_extensions.rs"]
mod source_extensions;
#[path = "../source_folding.rs"]
mod source_folding;
#[path = "../source_lifecycle.rs"]
mod source_lifecycle;
#[path = "../source_multiselection.rs"]
mod source_multiselection;
#[path = "../source_multiview.rs"]
mod source_multiview;
#[path = "../source_presentation.rs"]
mod source_presentation;
#[path = "../source_projection.rs"]
mod source_projection;
#[path = "../source_session.rs"]
mod source_session;
#[path = "../source_session_cost.rs"]
mod source_session_cost;
#[path = "../split.rs"]
mod split;
#[path = "../structured_composer.rs"]
mod structured_composer;
#[path = "../structured_table_geometry.rs"]
mod structured_table_geometry;
#[path = "../tabs.rs"]
mod tabs;
#[path = "../text_engine.rs"]
mod text_engine;
#[path = "../transformed_clip.rs"]
mod transformed_clip;
#[path = "../transitions.rs"]
mod transitions;
#[path = "../tray.rs"]
mod tray;
#[path = "../turns.rs"]
mod turns;
#[path = "../unified_viewport.rs"]
mod unified_viewport;
#[path = "../window.rs"]
mod window;
#[path = "../window_chrome.rs"]
mod window_chrome;
#[path = "../wrap.rs"]
mod wrap;
