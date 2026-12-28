//! Mounts a canvas: a box with an optional GPU effect, the app's drawing
//! over it, and what the pointer does on both.

use std::collections::HashMap;

use rndr_core::{
    children_of, set_parent, Absolute, EffectSlot, Entity, Layout, OwnsDrag, Semantics, Size,
    SurfaceSlot, World,
};
use rndr_paint::{Affine, CanvasPainter, CanvasRegistry};
use rndr_ui::UiError;

use super::{Route, Tree};
use crate::element::{Canvas, Draw};

/// What the pointer is in the middle of.
#[derive(Default)]
pub(crate) struct Pointing {
    /// The canvas a held button started on.
    pub captured: Option<Entity>,
    /// The slider that changed since the button went down.
    pub sliding: Option<Entity>,
    /// Where the pointer was last frame.
    pub last: Option<[f32; 2]>,
    /// Scrolling a canvas has claimed this frame.
    pub wheel: Option<(Entity, [f32; 2])>,
}

impl<A: Clone + 'static> Tree<A> {
    pub(super) fn canvas(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        canvas: Canvas<A>,
    ) -> Result<Entity, UiError> {
        let layout = Layout {
            width: canvas.width,
            height: canvas.height,
            ..Layout::column()
        };
        let entity = match old {
            Some(entity) => {
                world.insert(entity, layout);
                entity
            }
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                // The drawing is a child so that it paints over the effect.
                let entity = world.spawn((layout, OwnsDrag));
                let id = next_id(world);
                let over = world.spawn((
                    Layout {
                        width: Size::Fill,
                        height: Size::Fill,
                        ..Layout::column()
                    },
                    Absolute::fill(0.0), // design-lint: The drawing covers its canvas.
                    SurfaceSlot { id },
                ));
                set_parent(world, over, entity);
                set_parent(world, entity, parent);
                entity
            }
        };
        match canvas.effect {
            Some(effect) => {
                let slot = EffectSlot {
                    animated: canvas.animated,
                    ..EffectSlot::new(effect)
                };
                world.insert(entity, slot);
            }
            None => drop(world.remove::<EffectSlot>(entity)),
        }
        world.insert(
            entity,
            Semantics {
                name: Some(canvas.label),
                description: String::new(),
                readonly: false,
            },
        );
        draw(world, entity, canvas.draw);
        if let Some(send) = canvas.on_pointer {
            self.routes.insert(entity, Route::Pointer(send));
        }
        Ok(entity)
    }
}

/// Ids handed to `rndr_core`, kept away from small numbers an app might use.
const FIRST_ID: u64 = 0x6b69_7500_0000_0000;

/// What each canvas on screen draws. Painters are `Send`, and what a view
/// captures may not be, so the closures stay here.
#[derive(Default)]
struct Draws {
    /// How many ids were given out. They are not a tree's own, as each row of
    /// a list has a tree.
    given: u64,
    /// The canvas and its drawing, by the id of its slot.
    by_id: HashMap<u64, (Entity, Draw)>,
}

fn next_id(world: &mut World) -> u64 {
    if world.local::<Draws>().is_none() {
        world.insert_local(Draws::default());
    }
    let draws = world.local_mut::<Draws>().expect("inserted above");
    draws.given += 1;
    FIRST_ID + draws.given
}

/// Have the canvas at `entity` paint `draw`, or nothing.
fn draw(world: &mut World, entity: Entity, draw: Option<Draw>) {
    let slots = children_of(world, entity);
    let slot = slots
        .into_iter()
        .find_map(|e| world.get::<SurfaceSlot>(e).copied());
    let Some(SurfaceSlot { id }) = slot else {
        return;
    };
    let Some(draw) = draw else {
        forget(world, id);
        return;
    };
    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.insert(id, Painter { id });
    }
    if let Some(draws) = world.local_mut::<Draws>() {
        draws.by_id.insert(id, (entity, draw));
    }
}

struct Painter {
    id: u64,
}

impl CanvasPainter for Painter {
    fn paint(&self, world: &World, canvas: &mut rndr_paint::Canvas) {
        let drawing = world
            .local::<Draws>()
            .and_then(|draws| draws.by_id.get(&self.id));
        let Some((entity, draw)) = drawing else {
            return;
        };
        if let Some(rect) = world.get::<rndr_core::Rect>(*entity) {
            canvas.push_transform(Affine::translate(rect.x, rect.y));
            draw(world, canvas, [rect.w, rect.h]);
            canvas.pop_transform();
        }
    }
}

/// Let go of what canvases that are gone would draw.
pub(super) fn sweep(world: &mut World) {
    let Some(draws) = world.local::<Draws>() else {
        return;
    };
    let gone = draws.by_id.iter().filter(|(_, (e, _))| !world.is_alive(*e));
    let gone: Vec<u64> = gone.map(|(id, _)| *id).collect();
    for id in gone {
        forget(world, id);
    }
}

fn forget(world: &mut World, id: u64) {
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.remove(id);
    }
    if let Some(draws) = world.local_mut::<Draws>() {
        draws.by_id.remove(&id);
    }
}
