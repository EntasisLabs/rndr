//! Prop reads. A wrong type is reported and, when the value is obvious, used.

use crate::ctx::ProjectCtx;
use crate::error::ViewError;
use crate::node::{PropSlot, ViewNode};

pub(crate) fn warn(
    ctx: &mut ProjectCtx<'_>,
    node: &dyn ViewNode,
    prop: &str,
    message: impl Into<String>,
) {
    ctx.diagnostics
        .push(ViewError::at(node, Some(prop), message).diagnostic);
}

pub(crate) fn warn_unknown(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode, known: &[&str]) {
    let mut unknown = Vec::new();
    node.for_props(&mut |name, _| {
        if !known.contains(&name) && !unknown.iter().any(|seen: &String| seen == name) {
            unknown.push(name.to_string());
        }
    });
    for name in unknown {
        warn(
            ctx,
            node,
            &name,
            format!("unknown prop '{name}' is ignored"),
        );
    }
}

pub(crate) fn optional_text(
    ctx: &mut ProjectCtx<'_>,
    node: &dyn ViewNode,
    name: &str,
) -> Option<String> {
    let slot = node.prop(name)?;
    match slot {
        PropSlot::Text(value) => Some(value.to_string()),
        PropSlot::Unit => Some(String::new()),
        other => {
            let shown = other.display();
            warn(
                ctx,
                node,
                name,
                format!("expected text and received {other:?}; using '{shown}'"),
            );
            Some(shown.into_owned())
        }
    }
}

pub(crate) fn require_label(
    ctx: &mut ProjectCtx<'_>,
    node: &dyn ViewNode,
    name: &str,
) -> Result<String, ViewError> {
    match optional_text(ctx, node, name) {
        Some(text) if !text.trim().is_empty() => Ok(text),
        Some(_) => Err(ViewError::at(
            node,
            Some(name),
            format!("prop '{name}' is blank"),
        )),
        None => Err(ViewError::at(
            node,
            Some(name),
            format!("prop '{name}' is missing"),
        )),
    }
}

pub(crate) fn optional_bool(
    ctx: &mut ProjectCtx<'_>,
    node: &dyn ViewNode,
    name: &str,
    default: bool,
) -> bool {
    let Some(slot) = node.prop(name) else {
        return default;
    };
    match slot {
        PropSlot::Bool(value) => value,
        PropSlot::Text(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" => {
                warn(
                    ctx,
                    node,
                    name,
                    "expected Bool and received text 'true'; using true",
                );
                true
            }
            "false" => {
                warn(
                    ctx,
                    node,
                    name,
                    "expected Bool and received text 'false'; using false",
                );
                false
            }
            other => {
                warn(
                    ctx,
                    node,
                    name,
                    format!("expected Bool and received text '{other}'; using {default}"),
                );
                default
            }
        },
        PropSlot::Int(0) => {
            warn(
                ctx,
                node,
                name,
                "expected Bool and received Int 0; using false",
            );
            false
        }
        PropSlot::Int(1) => {
            warn(
                ctx,
                node,
                name,
                "expected Bool and received Int 1; using true",
            );
            true
        }
        other => {
            warn(
                ctx,
                node,
                name,
                format!("expected Bool and received {other:?}; using {default}"),
            );
            default
        }
    }
}

pub(crate) fn optional_float(
    ctx: &mut ProjectCtx<'_>,
    node: &dyn ViewNode,
    name: &str,
) -> Option<f64> {
    let slot = node.prop(name)?;
    match slot {
        PropSlot::Float(value) if value.is_finite() => Some(value),
        PropSlot::Float(_) => {
            warn(
                ctx,
                node,
                name,
                "expected a finite Float; ignoring this value",
            );
            None
        }
        PropSlot::Int(value) => {
            warn(
                ctx,
                node,
                name,
                format!("expected Float and received Int {value}; using {value}.0"),
            );
            Some(value as f64)
        }
        PropSlot::Text(text) => match text.trim().parse::<f64>() {
            Ok(value) if value.is_finite() => {
                warn(
                    ctx,
                    node,
                    name,
                    format!("expected Float and received text '{text}'; using {value}"),
                );
                Some(value)
            }
            _ => {
                warn(
                    ctx,
                    node,
                    name,
                    format!("expected Float and received text '{text}'; ignoring this value"),
                );
                None
            }
        },
        other => {
            warn(
                ctx,
                node,
                name,
                format!("expected Float and received {other:?}; ignoring this value"),
            );
            None
        }
    }
}

/// Fraction in `0.0..=1.0`. Out of range values are clamped.
pub(crate) fn unit_float(ctx: &mut ProjectCtx<'_>, node: &dyn ViewNode, name: &str) -> Option<f32> {
    let value = optional_float(ctx, node, name)?;
    if (0.0..=1.0).contains(&value) {
        Some(value as f32)
    } else {
        let clamped = value.clamp(0.0, 1.0);
        warn(
            ctx,
            node,
            name,
            format!("{value} is outside 0.0..=1.0; using {clamped}"),
        );
        Some(clamped as f32)
    }
}
