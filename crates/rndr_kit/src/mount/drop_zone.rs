//! Drop zones: where a file dragged in from the desktop lands, and the
//! dashed edge that shows which one it would.

use std::path::PathBuf;
use std::rc::Rc;

use rndr_core::{events, BorderSides, Entity, FileDrop, FileHover, FileHoverCancel, Rect, World};
use rndr_ui::{Token, UiError, UiTheme};

use super::{Kind, Route, Slot, Tree};
use crate::element::{DropZone, Send};
use crate::style::Style;

/// What a zone sends, and the files it takes.
pub(crate) struct DropRoute<A> {
    accepts: Rc<[String]>,
    drop: Option<Send<Vec<PathBuf>, A>>,
    hover: Option<Send<bool, A>>,
}
impl<A> Clone for DropRoute<A> {
    fn clone(&self) -> Self {
        Self {
            accepts: self.accepts.clone(),
            drop: self.drop.clone(),
            hover: self.hover.clone(),
        }
    }
}

/// Files being dragged over the window, and the zone they are over.
#[derive(Default)]
pub(crate) struct Over {
    paths: Vec<PathBuf>,
    point: Option<[f32; 2]>,
    zone: Option<Entity>,
}

impl<A: Clone + 'static> Tree<A> {
    /// A column that takes dropped files.
    pub(super) fn drop_zone(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        state: (&mut Style, &mut Vec<(&'static str, Slot)>),
        zone: DropZone<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let DropZone {
            stack,
            accepts,
            on_drop,
            on_hover,
        } = zone;
        let entity = self.stack(world, parent, old, Kind::DropZone, state, stack, path)?;
        let route = DropRoute {
            accepts: accepts.into(),
            drop: on_drop,
            hover: on_hover,
        };
        self.routes.insert(entity, Route::Drop(route));
        Ok(entity)
    }

    /// Turn this frame's file drags into what the zones send, and move the
    /// dashed edge to the zone the files are over.
    pub(crate) fn file_drags(&mut self, world: &mut World) -> Vec<A> {
        let mut out = Vec::new();
        let dropped: Vec<FileDrop> = events::<FileDrop>(world).to_vec();
        let mut over = self.over.take().unwrap_or_default();
        let was = over.zone;
        let ended = !dropped.is_empty() || !events::<FileHoverCancel>(world).is_empty();
        if ended {
            over = Over::default();
        }
        // A drop ends the drag: hovers reported with it are its own.
        if dropped.is_empty() {
            for hover in events::<FileHover>(world) {
                if !over.paths.contains(&hover.path) {
                    over.paths.push(hover.path.clone());
                }
                over.point = hover.position;
            }
        }
        // Each drop's paths, to the zone under its point, in order.
        let mut drops: Vec<(Entity, Vec<PathBuf>)> = Vec::new();
        for drop in &dropped {
            let paths = std::slice::from_ref(&drop.path);
            let Some((zone, taken)) = self.zone_at(world, drop.position, paths) else {
                continue;
            };
            match drops.iter_mut().find(|(z, _)| *z == zone) {
                Some((_, all)) => all.extend(taken),
                None => drops.push((zone, taken)),
            }
        }
        over.zone = if over.paths.is_empty() {
            None
        } else {
            self.zone_at(world, over.point, &over.paths)
                .map(|(zone, _)| zone)
        };
        if over.zone != was {
            if let Some(old) = was {
                world.remove::<BorderSides>(old);
                if let Some(Route::Drop(route)) = self.routes.get(&old) {
                    out.extend(route.hover.as_ref().map(|send| send(false)));
                }
            }
            if let Some(new) = over.zone {
                let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
                let mut edge = BorderSides::uniform(theme.color(Token::Accent), 2.0);
                edge.dash = Some([6.0, 4.0]);
                world.insert(new, edge);
                if let Some(Route::Drop(route)) = self.routes.get(&new) {
                    out.extend(route.hover.as_ref().map(|send| send(true)));
                }
            }
        }
        for (zone, paths) in drops {
            if let Some(Route::Drop(DropRoute {
                drop: Some(send), ..
            })) = self.routes.get(&zone)
            {
                out.push(send(paths));
            }
        }
        if !over.paths.is_empty() {
            self.over = Some(over);
        }
        out
    }

    /// The smallest zone under `point` that takes any of `paths`, and those
    /// it takes. With no point, the only zone there is.
    fn zone_at(
        &self,
        world: &World,
        point: Option<[f32; 2]>,
        paths: &[PathBuf],
    ) -> Option<(Entity, Vec<PathBuf>)> {
        let zones = self
            .routes
            .iter()
            .filter_map(|(entity, route)| match route {
                Route::Drop(route) => Some((*entity, route)),
                _ => None,
            });
        let taken = |route: &DropRoute<A>| -> Vec<PathBuf> {
            paths
                .iter()
                .filter(|p| DropZone::<A>::takes(&route.accepts, p))
                .cloned()
                .collect()
        };
        let Some([x, y]) = point else {
            let all: Vec<_> = zones.collect();
            let [(zone, route)] = all.as_slice() else {
                return None;
            };
            let taken = taken(route);
            return (!taken.is_empty()).then_some((*zone, taken));
        };
        zones
            .filter_map(|(zone, route)| {
                let rect = world.get::<Rect>(zone).copied()?;
                if !rect.contains(x, y) {
                    return None;
                }
                let taken = taken(route);
                (!taken.is_empty()).then_some((rect.w * rect.h, zone, taken))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, zone, taken)| (zone, taken))
    }
}
