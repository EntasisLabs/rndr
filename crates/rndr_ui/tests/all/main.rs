//! Every integration test in one binary: one link instead of one per file.

// Helper modules shared by several test files, compiled once.
#[path = "../../examples/support/data_editors_gallery.rs"]
mod data_editors_gallery_support;
#[path = "../../examples/support/operating.rs"]
mod operating_gallery;
#[path = "../support/gallery.rs"]
mod passive_gallery;
#[path = "../../examples/support/selection_gallery.rs"]
mod selection_gallery_support;
#[path = "../../examples/support/virtual_gallery.rs"]
mod virtual_gallery_support;

#[path = "../a2_adoption_boundary.rs"]
mod a2_adoption_boundary;
#[path = "../a2_malformed_controls.rs"]
mod a2_malformed_controls;
#[path = "../a2_nested_paint.rs"]
mod a2_nested_paint;
#[path = "../a2_operating.rs"]
mod a2_operating;
#[path = "../a2_states.rs"]
mod a2_states;
#[path = "../a2_toolbar_allocation.rs"]
mod a2_toolbar_allocation;
#[path = "../a2_toolbar_content_fit.rs"]
mod a2_toolbar_content_fit;
#[path = "../a2_toolbar_type_update.rs"]
mod a2_toolbar_type_update;
#[path = "../calendar.rs"]
mod calendar;
#[path = "../capture_identity.rs"]
mod capture_identity;
#[path = "../choices.rs"]
mod choices;
#[path = "../collection_chronology.rs"]
mod collection_chronology;
#[path = "../collections.rs"]
mod collections;
#[path = "../color_palette.rs"]
mod color_palette;
#[path = "../color_picker.rs"]
mod color_picker;
#[path = "../complete_gallery.rs"]
mod complete_gallery;
#[path = "../conversation.rs"]
mod conversation;
#[path = "../data_editors.rs"]
mod data_editors;
#[path = "../data_editors_gallery.rs"]
mod data_editors_gallery;
#[path = "../data_reconciliation_contract.rs"]
mod data_reconciliation_contract;
#[path = "../desktop_foundations.rs"]
mod desktop_foundations;
#[path = "../diff_presentation.rs"]
mod diff_presentation;
#[path = "../display_pieces.rs"]
mod display_pieces;
#[path = "../editing.rs"]
mod editing;
#[path = "../editor_scrollbar.rs"]
mod editor_scrollbar;
#[path = "../feedback.rs"]
mod feedback;
#[path = "../field_transactions.rs"]
mod field_transactions;
#[path = "../focus_visible.rs"]
mod focus_visible;
#[path = "../foundations.rs"]
mod foundations;
#[path = "../frost.rs"]
mod frost;
#[path = "../gallery_polish.rs"]
mod gallery_polish;
#[path = "../hands_on_polish.rs"]
mod hands_on_polish;
#[path = "../icon_button.rs"]
mod icon_button;
#[path = "../image_zoom.rs"]
mod image_zoom;
#[path = "../inputs.rs"]
mod inputs;
#[path = "../interaction_polish.rs"]
mod interaction_polish;
#[path = "../item_drag.rs"]
mod item_drag;
#[path = "../lifecycle_contract.rs"]
mod lifecycle_contract;
#[path = "../malformed_lifecycle.rs"]
mod malformed_lifecycle;
#[path = "../markdown_adversarial.rs"]
mod markdown_adversarial;
#[path = "../markdown_gallery.rs"]
mod markdown_gallery;
#[path = "../markdown_slots.rs"]
mod markdown_slots;
#[path = "../menu.rs"]
mod menu;
#[path = "../overlay_components.rs"]
mod overlay_components;
#[path = "../paint_evidence.rs"]
mod paint_evidence;
#[path = "../palette.rs"]
mod palette;
#[path = "../people_and_input.rs"]
mod people_and_input;
#[path = "../polish_review_editor.rs"]
mod polish_review_editor;
#[path = "../reading_measure.rs"]
mod reading_measure;
#[path = "../reconciliation_equivalence.rs"]
mod reconciliation_equivalence;
#[path = "../refinement.rs"]
mod refinement;
#[path = "../refinement_release.rs"]
mod refinement_release;
#[path = "../rolling_number.rs"]
mod rolling_number;
#[path = "../scene_lit_surfaces.rs"]
mod scene_lit_surfaces;
#[path = "../scroll_installation.rs"]
mod scroll_installation;
#[path = "../selection.rs"]
mod selection;
#[path = "../selection_corrections.rs"]
mod selection_corrections;
#[path = "../selection_gallery.rs"]
mod selection_gallery;
#[path = "../selection_independent_review.rs"]
mod selection_independent_review;
#[path = "../selection_modes.rs"]
mod selection_modes;
#[path = "../selection_scope.rs"]
mod selection_scope;
#[path = "../sheet.rs"]
mod sheet;
#[path = "../sidebar.rs"]
mod sidebar;
#[path = "../source_tools.rs"]
mod source_tools;
#[path = "../split_sash.rs"]
mod split_sash;
#[path = "../structured.rs"]
mod structured;
#[path = "../structured_defaults.rs"]
mod structured_defaults;
#[path = "../structured_extensions.rs"]
mod structured_extensions;
#[path = "../tab_strip.rs"]
mod tab_strip;
#[path = "../tree.rs"]
mod tree;
#[path = "../tune.rs"]
mod tune;
#[path = "../variable_list.rs"]
mod variable_list;
#[path = "../virtual_gallery.rs"]
mod virtual_gallery;
#[path = "../virtual_list.rs"]
mod virtual_list;
#[path = "../virtual_reconciliation_contract.rs"]
mod virtual_reconciliation_contract;
#[path = "../window_controls.rs"]
mod window_controls;
#[path = "../workspace_controls.rs"]
mod workspace_controls;
#[path = "../workspace_panes.rs"]
mod workspace_panes;
