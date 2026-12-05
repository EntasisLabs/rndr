//! v0 widget adapters. Each function mounts an existing `rndr_ui` widget.

use rndr_core::fx::Glow;
use rndr_core::{light, set_parent, Entity, Label, Layout, Material, Parent, Size};
use rndr_ui::controls::{Button, ButtonProps, ButtonVariant};
use rndr_ui::inputs::{Slider, SliderProps};
use rndr_ui::selection::{Checkbox, SelectionProps};
use rndr_ui::{
    parse_color_hex, text, Avatar, AvatarProps, AvatarStatus, Badge, BadgeTone, Callout, Card,
    Feedback, ProgressBar, ProgressRing, Spinner, Surface, SurfaceAppearance, Switch, Token,
    Typography, UiColor, UiError, UiRecipe, UiStyle, UiTheme,
};

use crate::ctx::{EvictFn, ProjectCtx, Projected};
use crate::error::ViewError;
use crate::events::{self, EventRoute};
use crate::node::ViewNode;
use crate::props::{
    optional_bool, optional_float, optional_text, require_label, unit_float, warn, warn_unknown,
};

pub(crate) struct Behavior {
    pub name: &'static str,
    pub project: crate::ctx::ProjectFn,
    pub update: crate::ctx::UpdateFn,
    pub events: &'static [EventRoute],
    pub on_evict: EvictFn,
}

const SWITCH_EVENTS: &[EventRoute] = &[EventRoute {
    source: "SwitchChanged",
    event: "change",
    drain: events::drain_switch,
}];

const CHECKBOX_EVENTS: &[EventRoute] = &[EventRoute {
    source: "SelectionChange",
    event: "change",
    drain: events::drain_checkbox,
}];

const SLIDER_EVENTS: &[EventRoute] = &[EventRoute {
    source: "SliderChange",
    event: "change",
    drain: events::drain_slider,
}];

const BUTTON_EVENTS: &[EventRoute] = &[EventRoute {
    source: "ActionIntent",
    event: "click",
    drain: events::drain_button,
}];

pub(crate) const BEHAVIORS: &[Behavior] = &[
    Behavior {
        name: "Card",
        project: project_card,
        update: update_card,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "Surface",
        project: project_surface,
        update: update_surface,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "Callout",
        project: project_callout,
        update: update_callout,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "Badge",
        project: project_badge,
        update: update_badge,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "Switch",
        project: project_switch,
        update: update_switch,
        events: SWITCH_EVENTS,
        on_evict: evict_noop,
    },
    Behavior {
        name: "Checkbox",
        project: project_checkbox,
        update: update_checkbox,
        events: CHECKBOX_EVENTS,
        on_evict: evict_noop,
    },
    Behavior {
        name: "Slider",
        project: project_slider,
        update: update_slider,
        events: SLIDER_EVENTS,
        on_evict: evict_noop,
    },
    Behavior {
        name: "ProgressBar",
        project: project_progress_bar,
        update: update_progress_bar,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "ProgressRing",
        project: project_progress_ring,
        update: update_progress_ring,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "Spinner",
        project: project_spinner,
        update: update_spinner,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "Avatar",
        project: project_avatar,
        update: update_avatar,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "Button",
        project: project_button,
        update: update_button,
        events: BUTTON_EVENTS,
        on_evict: evict_noop,
    },
    Behavior {
        name: "Text",
        project: project_text,
        update: update_text,
        events: &[],
        on_evict: evict_noop,
    },
    Behavior {
        name: "Glow",
        project: project_glow,
        update: update_glow,
        events: &[],
        on_evict: evict_glow,
    },
];

fn evict_noop(_ctx: &mut ProjectCtx<'_>, _entity: Entity) {}

fn evict_glow(ctx: &mut ProjectCtx<'_>, entity: Entity) {
    ctx.world.remove::<Glow>(entity);
}

fn parent_of(
    ctx: &ProjectCtx<'_>,
    node: &dyn ViewNode,
    entity: Entity,
) -> Result<Entity, ViewError> {
    ctx.world
        .get::<Parent>(entity)
        .map(|parent| parent.entity)
        .filter(|parent| ctx.world.is_alive(*parent))
        .ok_or_else(|| ViewError::at(node, None, "the widget has no live parent"))
}

fn mount_err(node: &dyn ViewNode, err: UiError) -> ViewError {
    let message = match err {
        UiError::Stale => "the parent or widget is stale",
        UiError::IdentityConflict => "this key is already a different widget",
        UiError::InvalidAdoption => "the widget rejected the child",
        UiError::InvalidProps => "the widget rejected these props",
    };
    ViewError::at(node, None, message)
}

fn same_root(node: &dyn ViewNode, entity: Entity, projected: Projected) -> Result<(), ViewError> {
    if projected.root == entity {
        Ok(())
    } else {
        Err(ViewError::at(node, None, "update replaced the widget root"))
    }
}

fn project_card(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_card(ctx, parent, node)
}

fn update_card(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_card(ctx, parent, node)?)
}

fn mount_card(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    let title = optional_text(ctx, node, "title").unwrap_or_default();
    let id = ctx.ui_id(node.key());
    let handle = Card::mount(ctx.world, parent, id, &title).map_err(|err| mount_err(node, err))?;
    apply_face(ctx, node, handle.root, &["title", "surface", "elevation"]);
    Ok(Projected {
        root: handle.root,
        content: handle.content,
    })
}

fn project_surface(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_surface(ctx, parent, node)
}

fn update_surface(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_surface(ctx, parent, node)?)
}

fn mount_surface(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    let name = optional_text(ctx, node, "surface");
    let kind = surface_kind(name.as_deref());
    let id = ctx.ui_id(node.key());
    let handle = kind
        .mount(ctx.world, parent, id)
        .map_err(|err| mount_err(node, err))?;
    apply_face_named(
        ctx,
        node,
        handle.root,
        name.as_deref(),
        &["surface", "elevation"],
    );
    Ok(Projected {
        root: handle.root,
        content: handle.content,
    })
}

fn project_callout(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_callout(ctx, parent, node)
}

fn update_callout(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_callout(ctx, parent, node)?)
}

fn mount_callout(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["title", "tone"]);
    let title = optional_text(ctx, node, "title").unwrap_or_default();
    let tone = feedback_tone(ctx, node);
    let id = ctx.ui_id(node.key());
    let handle =
        Callout::mount(ctx.world, parent, id, tone, &title).map_err(|err| mount_err(node, err))?;
    Ok(Projected {
        root: handle.root,
        content: handle.content,
    })
}

fn project_badge(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_badge(ctx, parent, node)
}

fn update_badge(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_badge(ctx, parent, node)?)
}

fn mount_badge(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["label", "tone"]);
    let label = require_label(ctx, node, "label")?;
    let tone = badge_tone(ctx, node);
    let id = ctx.ui_id(node.key());
    let handle =
        Badge::mount(ctx.world, parent, id, &label, tone).map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_switch(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_switch(ctx, parent, node)
}

fn update_switch(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_switch(ctx, parent, node)?)
}

fn mount_switch(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["label", "value", "enabled"]);
    let label = require_label(ctx, node, "label")?;
    let value = controlled_bool(ctx, node, "value");
    let enabled = optional_bool(ctx, node, "enabled", true);
    let id = ctx.ui_id(node.key());
    let handle = Switch::mount(ctx.world, parent, id, &label, value, enabled)
        .map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_checkbox(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_checkbox(ctx, parent, node)
}

fn update_checkbox(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_checkbox(ctx, parent, node)?)
}

fn mount_checkbox(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["label", "value", "enabled"]);
    let label = require_label(ctx, node, "label")?;
    let value = controlled_bool(ctx, node, "value");
    let enabled = optional_bool(ctx, node, "enabled", true);
    let mut props = SelectionProps::new(label);
    props.enabled = enabled;
    let id = ctx.ui_id(node.key());
    let handle =
        Checkbox::mount(ctx.world, parent, id, props, value).map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_slider(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_slider(ctx, parent, node)
}

fn update_slider(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_slider(ctx, parent, node)?)
}

fn mount_slider(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(
        ctx,
        node,
        &["label", "value", "min", "max", "step", "enabled"],
    );
    let label = require_label(ctx, node, "label")?;
    let enabled = optional_bool(ctx, node, "enabled", true);
    let mut props = SliderProps::new(label);
    props.enabled = enabled;
    let mut range = props.range;
    let mut edited = false;
    if let Some(min) = optional_float(ctx, node, "min") {
        range.min = min;
        edited = true;
    }
    if let Some(max) = optional_float(ctx, node, "max") {
        range.max = max;
        edited = true;
    }
    if let Some(step) = optional_float(ctx, node, "step") {
        range.step = step;
        edited = true;
    }
    if edited {
        if range.min < range.max && range.step.is_finite() && range.step > 0.0 {
            props.range = range;
        } else {
            warn(
                ctx,
                node,
                "min",
                "range needs min < max and step > 0; using 0 to 100 step 1",
            );
        }
    }
    let value = match optional_float(ctx, node, "value") {
        Some(value) => value,
        None => {
            warn(
                ctx,
                node,
                "value",
                format!(
                    "value is missing; showing {} until the host passes it",
                    props.range.min
                ),
            );
            props.range.min
        }
    };
    let id = ctx.ui_id(node.key());
    let handle =
        Slider::mount(ctx.world, parent, id, props, value).map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_progress_bar(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_progress_bar(ctx, parent, node)
}

fn update_progress_bar(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_progress_bar(ctx, parent, node)?)
}

fn mount_progress_bar(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["label", "value", "busy"]);
    let label = require_label(ctx, node, "label")?;
    let value = progress_value(ctx, node);
    let id = ctx.ui_id(node.key());
    let handle = ProgressBar::mount(ctx.world, parent, id, &label, value)
        .map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_progress_ring(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_progress_ring(ctx, parent, node)
}

fn update_progress_ring(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_progress_ring(ctx, parent, node)?)
}

fn mount_progress_ring(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["label", "value", "busy", "size"]);
    let label = require_label(ctx, node, "label")?;
    let value = progress_value(ctx, node);
    let size = positive_size(ctx, node, "size", 24.0);
    let id = ctx.ui_id(node.key());
    let handle = ProgressRing::mount(ctx.world, parent, id, &label, value, size)
        .map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_spinner(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_spinner(ctx, parent, node)
}

fn update_spinner(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_spinner(ctx, parent, node)?)
}

fn mount_spinner(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["label", "size"]);
    let label = require_label(ctx, node, "label")?;
    let size = positive_size(ctx, node, "size", 16.0);
    let id = ctx.ui_id(node.key());
    let handle =
        Spinner::mount(ctx.world, parent, id, &label, size).map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_avatar(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_avatar(ctx, parent, node)
}

fn update_avatar(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_avatar(ctx, parent, node)?)
}

fn mount_avatar(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["name", "size", "status"]);
    let name = require_label(ctx, node, "name")?;
    let mut props = AvatarProps::new(name);
    if let Some(size) = optional_float(ctx, node, "size") {
        if size.is_finite() && size > 0.0 {
            props = props.size(size as f32);
        } else {
            warn(ctx, node, "size", "size must be positive; using 32");
        }
    }
    if let Some(status) = avatar_status(ctx, node) {
        props = props.status(status);
    }
    let id = ctx.ui_id(node.key());
    let handle = Avatar::mount(ctx.world, parent, id, props).map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_button(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    mount_button(ctx, parent, node)
}

fn update_button(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    let parent = parent_of(ctx, node, entity)?;
    same_root(node, entity, mount_button(ctx, parent, node)?)
}

fn mount_button(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["label", "variant", "enabled"]);
    let label = require_label(ctx, node, "label")?;
    let variant = button_variant(ctx, node);
    let enabled = optional_bool(ctx, node, "enabled", true);
    let mut props = ButtonProps::new(label, ctx.button_intent);
    props.variant = variant;
    props.enabled = enabled;
    let id = ctx.ui_id(node.key());
    let handle = Button::mount(ctx.world, parent, id, props).map_err(|err| mount_err(node, err))?;
    Ok(leaf(handle.root))
}

fn project_text(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    warn_unknown(ctx, node, &["content", "role"]);
    let content = text_content(ctx, node);
    let role = typography_role(ctx, node);
    let entity = text(ctx.world, parent, &content, role).map_err(|err| mount_err(node, err))?;
    Ok(leaf(entity))
}

fn update_text(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    warn_unknown(ctx, node, &["content", "role"]);
    if !ctx.world.is_alive(entity) || !ctx.world.has::<Label>(entity) {
        return Err(ViewError::at(node, None, "text entity is stale"));
    }
    let content = text_content(ctx, node);
    let role = typography_role(ctx, node);
    ctx.world.get_mut::<Label>(entity).unwrap().text = content;
    ctx.world.insert(entity, text_recipe(role));
    Ok(())
}

fn project_glow(
    ctx: &mut ProjectCtx<'_>,
    parent: Entity,
    node: &dyn ViewNode,
) -> Result<Projected, ViewError> {
    let entity = ctx.world.spawn((Layout {
        width: Size::Fill,
        ..Layout::column()
    },));
    set_parent(ctx.world, entity, parent);
    apply_glow(ctx, node, entity);
    Ok(Projected {
        root: entity,
        content: entity,
    })
}

fn update_glow(
    ctx: &mut ProjectCtx<'_>,
    entity: Entity,
    node: &dyn ViewNode,
) -> Result<(), ViewError> {
    if !ctx.world.is_alive(entity) {
        return Err(ViewError::at(node, None, "glow entity is stale"));
    }
    apply_glow(ctx, node, entity);
    Ok(())
}

fn apply_glow(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode, entity: Entity) {
    warn_unknown(ctx, node, &["color", "radius", "intensity"]);
    let theme = ctx.world.resource::<UiTheme>().cloned().unwrap_or_default();
    let mut color = theme.color(Token::Accent);
    if let Some(text) = optional_text(ctx, node, "color") {
        if !text.trim().is_empty() {
            match parse_color_hex(&text) {
                Some(parsed) => color = parsed,
                None => warn(
                    ctx,
                    node,
                    "color",
                    format!("could not read '{text}' as #RRGGBB; using the accent color"),
                ),
            }
        }
    }
    let mut glow = Glow::new(color);
    if let Some(radius) = optional_float(ctx, node, "radius") {
        let clamped = radius.clamp(1.0, 96.0);
        if (clamped - radius).abs() > f64::EPSILON {
            warn(
                ctx,
                node,
                "radius",
                format!("{radius} is outside 1..=96; using {clamped}"),
            );
        }
        glow = glow.radius(clamped as f32);
    }
    if let Some(intensity) = optional_float(ctx, node, "intensity") {
        let clamped = intensity.clamp(0.0, 1.0);
        if (clamped - intensity).abs() > f64::EPSILON {
            warn(
                ctx,
                node,
                "intensity",
                format!("{intensity} is outside 0..=1; using {clamped}"),
            );
        }
        glow = glow.intensity(clamped as f32);
    }
    ctx.world.insert(entity, glow);
}

fn leaf(root: Entity) -> Projected {
    Projected {
        root,
        content: root,
    }
}

fn text_content(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode) -> String {
    match optional_text(ctx, node, "content") {
        Some(content) => content,
        None => {
            warn(
                ctx,
                node,
                "content",
                "content is missing; showing empty text",
            );
            String::new()
        }
    }
}

fn text_recipe(role: Typography) -> UiRecipe {
    let foreground = if matches!(
        role,
        Typography::Secondary | Typography::Caption | Typography::Overline
    ) {
        Token::Secondary
    } else {
        Token::Text
    };
    UiRecipe(UiStyle {
        foreground: Some(foreground.into()),
        typography: Some(role),
        ..UiStyle::default()
    })
}

fn typography_role(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode) -> Typography {
    let Some(role) = optional_text(ctx, node, "role") else {
        return Typography::Reading;
    };
    match role.trim().to_ascii_lowercase().as_str() {
        "label" => Typography::Label,
        "emphasis" => Typography::Emphasis,
        "secondary" => Typography::Secondary,
        "caption" => Typography::Caption,
        "overline" => Typography::Overline,
        "reading" => Typography::Reading,
        "heading" => Typography::Heading,
        "title" => Typography::Title,
        "code" => Typography::Code,
        other => {
            warn(
                ctx,
                node,
                "role",
                format!("unknown typography role '{other}'; using reading"),
            );
            Typography::Reading
        }
    }
}

fn button_variant(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode) -> ButtonVariant {
    let Some(variant) = optional_text(ctx, node, "variant") else {
        return ButtonVariant::Secondary;
    };
    match variant.trim().to_ascii_lowercase().as_str() {
        "primary" => ButtonVariant::Primary,
        "secondary" => ButtonVariant::Secondary,
        "quiet" => ButtonVariant::Quiet,
        "destructive" => ButtonVariant::Destructive,
        other => {
            warn(
                ctx,
                node,
                "variant",
                format!("unknown variant '{other}'; using secondary"),
            );
            ButtonVariant::Secondary
        }
    }
}

fn feedback_tone(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode) -> Feedback {
    let Some(tone) = optional_text(ctx, node, "tone") else {
        return Feedback::Info;
    };
    match tone.trim().to_ascii_lowercase().as_str() {
        "info" => Feedback::Info,
        "success" => Feedback::Success,
        "warning" => Feedback::Warning,
        "danger" => Feedback::Danger,
        other => {
            warn(
                ctx,
                node,
                "tone",
                format!("unknown tone '{other}'; using info"),
            );
            Feedback::Info
        }
    }
}

fn badge_tone(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode) -> BadgeTone {
    let Some(tone) = optional_text(ctx, node, "tone") else {
        return BadgeTone::Neutral;
    };
    match tone.trim().to_ascii_lowercase().as_str() {
        "neutral" => BadgeTone::Neutral,
        "accent" => BadgeTone::Accent,
        "info" => BadgeTone::Info,
        "success" => BadgeTone::Success,
        "warning" => BadgeTone::Warning,
        "danger" => BadgeTone::Danger,
        other => {
            warn(
                ctx,
                node,
                "tone",
                format!("unknown tone '{other}'; using neutral"),
            );
            BadgeTone::Neutral
        }
    }
}

fn avatar_status(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode) -> Option<AvatarStatus> {
    let status = optional_text(ctx, node, "status")?;
    match status.trim().to_ascii_lowercase().as_str() {
        "" | "none" => None,
        "online" => Some(AvatarStatus::Online),
        "away" => Some(AvatarStatus::Away),
        "busy" => Some(AvatarStatus::Busy),
        "offline" => Some(AvatarStatus::Offline),
        other => {
            warn(
                ctx,
                node,
                "status",
                format!("unknown status '{other}'; omitting the presence dot"),
            );
            None
        }
    }
}

fn controlled_bool(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode, name: &str) -> bool {
    if node.prop(name).is_none() {
        warn(
            ctx,
            node,
            name,
            format!("prop '{name}' is missing; showing false until the host passes it"),
        );
        return false;
    }
    optional_bool(ctx, node, name, false)
}

fn progress_value(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode) -> Option<f32> {
    if optional_bool(ctx, node, "busy", false) {
        return None;
    }
    Some(unit_float(ctx, node, "value").unwrap_or(0.0))
}

fn positive_size(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode, name: &str, default: f32) -> f32 {
    match optional_float(ctx, node, name) {
        None => default,
        Some(size) if size.is_finite() && size > 0.0 && size <= 512.0 => size as f32,
        Some(size) => {
            warn(
                ctx,
                node,
                name,
                format!("{size} is not a size in 0..=512; using {default}"),
            );
            default
        }
    }
}

fn surface_kind(name: Option<&str>) -> Surface {
    match name
        .unwrap_or("canvas")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "navigation" => Surface::Navigation,
        "content" => Surface::Content,
        "raised" => Surface::Raised,
        "overlay" => Surface::Overlay,
        "transparent" | "clear" => Surface::Transparent,
        "glass" => Surface::Glass,
        "material" => Surface::Material,
        "panel" => Surface::Panel,
        _ => Surface::Canvas,
    }
}

fn apply_face(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode, root: Entity, known: &[&str]) {
    let name = optional_text(ctx, node, "surface");
    apply_face_named(ctx, node, root, name.as_deref(), known);
}

fn apply_face_named(
    ctx: &mut ProjectCtx<'_>,
    node: &dyn ViewNode,
    root: Entity,
    name: Option<&str>,
    known: &[&str],
) {
    warn_unknown(ctx, node, known);
    match name {
        None => {
            ctx.world.remove::<SurfaceAppearance>(root);
        }
        Some(name) => match parse_face(name) {
            Face::Recipe => {
                ctx.world.remove::<SurfaceAppearance>(root);
            }
            Face::Paint(appearance) => {
                ctx.world.insert(root, appearance);
            }
            Face::Unknown => {
                warn(
                    ctx,
                    node,
                    "surface",
                    format!(
                        "unknown surface '{name}'. Expected glass, material, panel, canvas, navigation, content, raised, overlay, transparent, or solid"
                    ),
                );
                ctx.world.remove::<SurfaceAppearance>(root);
            }
        },
    }
    match optional_float(ctx, node, "elevation") {
        Some(height) if height > 0.0 => {
            let clamped = height.min(256.0) as f32;
            if height > 256.0 {
                warn(
                    ctx,
                    node,
                    "elevation",
                    format!("{height} is above 256; using {clamped}"),
                );
            }
            ctx.world.insert(root, light::Elevation(clamped));
        }
        Some(0.0) => {
            ctx.world.remove::<light::Elevation>(root);
        }
        Some(height) => {
            warn(
                ctx,
                node,
                "elevation",
                format!("{height} is not a positive height; clearing elevation"),
            );
            ctx.world.remove::<light::Elevation>(root);
        }
        None => {
            ctx.world.remove::<light::Elevation>(root);
        }
    }
}

enum Face {
    Recipe,
    Paint(SurfaceAppearance),
    Unknown,
}

fn parse_face(name: &str) -> Face {
    match name.trim().to_ascii_lowercase().as_str() {
        "solid" => Face::Recipe,
        "glass" => Face::Paint(SurfaceAppearance::glass(Material::glass(), Token::Glass)),
        "material" => Face::Paint(SurfaceAppearance::glass(Material::glass(), Token::Material)),
        "panel" => Face::Paint(SurfaceAppearance::glass(Material::glass(), Token::Panel)),
        "canvas" => Face::Paint(SurfaceAppearance::Solid(Token::Canvas.into())),
        "navigation" => Face::Paint(SurfaceAppearance::Solid(Token::Navigation.into())),
        "content" => Face::Paint(SurfaceAppearance::Solid(Token::Content.into())),
        "raised" => Face::Paint(SurfaceAppearance::Solid(Token::Raised.into())),
        "overlay" => Face::Paint(SurfaceAppearance::Solid(Token::Overlay.into())),
        "transparent" | "clear" => Face::Paint(SurfaceAppearance::Solid(UiColor::Explicit(
            // design-lint: transparent surface prop reveals the parent
            rndr_core::Color::TRANSPARENT,
        ))),
        _ => Face::Unknown,
    }
}
