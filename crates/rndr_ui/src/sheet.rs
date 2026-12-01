//! Sheets and drawers: a surface on a window edge you drag, flick or step
//! between resting positions, built on [`physics::Draggable`].
//!
//! A [`Sheet`] rests on one of its [`SheetProps::detents`], each the part of
//! it that shows. A bottom sheet has a grabber and drags from it or from its
//! content; a drawer drags from anywhere on it. Content goes in
//! [`SheetHandle::content`], a scroll port that shares drags with the sheet:
//! pulling content back to its start scrolls it first, then moves the sheet.
//! Arrow keys step between detents when the sheet has focus, and the sheet
//! lifts while held.
use crate::lifecycle::{find_keyed_child, require_layout_parent};
use crate::{Corner, SurfaceAppearance, Token, UiError, UiId, UiRecipe, UiStyle};
use rndr_core::physics::{self, DragAxis, Draggable};
use rndr_core::*;

/// Which window edge a [`Sheet`] comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SheetEdge {
    /// Rises from the bottom, with a grabber.
    #[default]
    Bottom,
    /// Slides in from the left.
    Left,
    /// Slides in from the right.
    Right,
}

/// What a [`Sheet`] looks like and where it rests.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetProps {
    /// Accessible name.
    pub label: String,
    /// Edge it comes from.
    pub edge: SheetEdge,
    /// Full size across the edge it comes from: height for a bottom sheet,
    /// width for a drawer.
    pub size: f32,
    /// Visible sizes it rests on, in points, from least to most open. The
    /// first is where it starts; zero hides it.
    pub detents: Vec<f32>,
    /// Face. `None` uses the theme's overlay surface.
    pub appearance: Option<SurfaceAppearance>,
}

impl SheetProps {
    /// A bottom sheet `size` points tall resting closed (a 72-point peek),
    /// half open or fully open.
    pub fn new(label: impl Into<String>, size: f32) -> Self {
        Self {
            label: label.into(),
            edge: SheetEdge::Bottom,
            size,
            detents: vec![72.0, size * 0.5, size],
            appearance: None,
        }
    }

    /// Come from `edge` instead.
    pub fn edge(mut self, edge: SheetEdge) -> Self {
        self.edge = edge;
        self
    }

    /// Rest on these visible sizes, from least to most open.
    pub fn detents(mut self, detents: impl IntoIterator<Item = f32>) -> Self {
        self.detents = detents.into_iter().collect();
        self
    }

    /// Use `appearance` for the face.
    pub fn appearance(mut self, appearance: SurfaceAppearance) -> Self {
        self.appearance = Some(appearance);
        self
    }
}

/// Edge surface with resting positions. See the [module docs](self).
pub struct Sheet;

/// A mounted [`Sheet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetHandle {
    /// The sheet surface.
    pub root: Entity,
    /// Grabber bar on a bottom sheet; the root on a drawer.
    pub grabber: Entity,
    /// Scroll port for the sheet's content.
    pub content: Entity,
}

#[derive(Clone)]
struct SheetKey {
    id: UiId,
    grabber: Entity,
    content: Entity,
    props: SheetProps,
}
impl Component for SheetKey {}

pub(crate) fn key_at(world: &World, entity: Entity) -> Option<UiId> {
    world.get::<SheetKey>(entity).map(|key| key.id)
}

/// Detents in snap order: the keyboard's previous and next.
///
/// Arrow up opens a bottom sheet and arrow right opens a left drawer, so a
/// bottom or right sheet lists its snaps from most to least open.
fn order(props: &SheetProps) -> Vec<f32> {
    let mut d: Vec<f32> = props
        .detents
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, props.size))
        .collect();
    if d.is_empty() {
        d.push(0.0);
    }
    if props.edge != SheetEdge::Left {
        d.reverse();
    }
    d
}

/// Offset from the closed-most rest for a visible size.
fn offset_for(props: &SheetProps, visible: f32) -> [f32; 2] {
    let base = first(props);
    match props.edge {
        SheetEdge::Bottom => [0.0, -(visible - base)],
        SheetEdge::Left => [visible - base, 0.0],
        SheetEdge::Right => [-(visible - base), 0.0],
    }
}

fn first(props: &SheetProps) -> f32 {
    props
        .detents
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(f32::INFINITY, f32::min)
        .clamp(0.0, props.size.max(0.0))
}

fn draggable(props: &SheetProps, grabber: Option<Entity>) -> Draggable {
    let snaps: Vec<[f32; 2]> = order(props)
        .into_iter()
        .map(|v| offset_for(props, v))
        .collect();
    let (lo, hi) = snaps
        .iter()
        .fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), s| {
            (
                [lo[0].min(s[0]), lo[1].min(s[1])],
                [hi[0].max(s[0]), hi[1].max(s[1])],
            )
        });
    let axis = if props.edge == SheetEdge::Bottom {
        DragAxis::Y
    } else {
        DragAxis::X
    };
    let mut drag = Draggable::new()
        .axis(axis)
        .bounds(lo, hi)
        .snaps(snaps)
        .lift(8.0)
        .scroll_handoff();
    drag.handle = grabber;
    drag
}

impl Sheet {
    /// Mount or update a sheet on `parent`, which should fill the window
    /// (or the area the sheet belongs to). A remount keeps where the sheet
    /// rests.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: SheetProps,
    ) -> Result<SheetHandle, UiError> {
        require_layout_parent(world, parent)?;
        if props.label.trim().is_empty() || !props.size.is_finite() || props.size <= 0.0 {
            return Err(UiError::InvalidProps);
        }
        let base = first(&props);
        let hidden = props.size - base;
        let (layout, at) = match props.edge {
            SheetEdge::Bottom => (
                Layout {
                    width: Size::Fill,
                    height: Size::Px(props.size),
                    ..Layout::column()
                },
                Absolute {
                    left: Some(0.0),
                    right: Some(0.0),
                    bottom: Some(-hidden),
                    ..Absolute::default()
                },
            ),
            SheetEdge::Left | SheetEdge::Right => (
                Layout {
                    width: Size::Px(props.size),
                    height: Size::Fill,
                    ..Layout::column()
                },
                Absolute {
                    top: Some(0.0),
                    bottom: Some(0.0),
                    left: (props.edge == SheetEdge::Left).then_some(-hidden),
                    right: (props.edge == SheetEdge::Right).then_some(-hidden),
                },
            ),
        };
        if let Some(root) = find_keyed_child(world, parent, id) {
            let key = world
                .get::<SheetKey>(root)
                .cloned()
                .ok_or(UiError::IdentityConflict)?;
            if key.props.edge != props.edge {
                return Err(UiError::InvalidProps);
            }
            let rest = physics::snap_index(world, root);
            world.insert(root, layout);
            world.insert(root, at);
            let grabber = (props.edge == SheetEdge::Bottom).then_some(key.grabber);
            world.insert(root, draggable(&props, grabber));
            style(world, root, &props);
            world.insert(
                root,
                SheetKey {
                    props: props.clone(),
                    ..key.clone()
                },
            );
            if let Some(rest) = rest {
                physics::snap_to(world, root, rest);
            }
            return Ok(SheetHandle {
                root,
                grabber: key.grabber,
                content: key.content,
            });
        }
        let root = world.spawn((layout, at));
        set_parent(world, root, parent);
        let grabber = if props.edge == SheetEdge::Bottom {
            let row = world.spawn((
                Layout {
                    width: Size::Fill,
                    height: Size::Px(24.0),
                    ..Layout::column()
                },
                Align::center(),
            ));
            set_parent(world, row, root);
            let pill = world.spawn((
                Layout {
                    width: Size::Px(40.0),
                    height: Size::Px(5.0),
                    ..Layout::column()
                },
                Radius(2.5), // design-lint: Fully rounded 5-point grabber pill.
                UiRecipe(UiStyle {
                    background: Some(Token::StrongStroke.into()),
                    ..Default::default()
                }),
            ));
            set_parent(world, pill, row);
            row
        } else {
            root
        };
        let content = world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                padding: crate::Space::X16.points(),
                gap: crate::Space::X8.points(),
                ..Layout::column()
            },
            Scroll::default(),
        ));
        set_parent(world, content, root);
        let handle = (props.edge == SheetEdge::Bottom).then_some(grabber);
        world.insert(root, draggable(&props, handle));
        world.insert(root, light::Elevation(10.0));
        world.insert(root, Focusable);
        world.insert(root, AccessMark(AccessRole::Group));
        world.insert(
            root,
            SheetKey {
                id,
                grabber,
                content,
                props: props.clone(),
            },
        );
        style(world, root, &props);
        // It starts on its least open detent.
        let start = order(&props)
            .iter()
            .position(|v| (*v - first(&props)).abs() < 1e-3)
            .unwrap_or(0);
        physics::snap_to(world, root, start);
        Ok(SheetHandle {
            root,
            grabber,
            content,
        })
    }
}

fn style(world: &mut World, root: Entity, props: &SheetProps) {
    world.insert(
        root,
        Semantics {
            name: Some(props.label.clone()),
            ..Default::default()
        },
    );
    let r = Corner::Overlay.points() + 8.0;
    // Round only the corners away from the edge it comes from.
    world.insert(
        root,
        Corners(match props.edge {
            SheetEdge::Bottom => [r, r, 0.0, 0.0],
            SheetEdge::Left => [0.0, r, r, 0.0],
            SheetEdge::Right => [r, 0.0, 0.0, r],
        }),
    );
    world.insert(root, CornerSmoothing::CONTINUOUS);
    match props.appearance {
        Some(appearance) => {
            world.insert(root, appearance);
        }
        None => {
            world.remove::<SurfaceAppearance>(root);
            world.insert(
                root,
                UiRecipe(UiStyle {
                    background: Some(Token::Overlay.into()),
                    ..Default::default()
                }),
            );
        }
    }
}

impl SheetHandle {
    /// Detent it rests on or is moving to, as an index into
    /// [`SheetProps::detents`].
    pub fn detent(self, world: &World) -> Option<usize> {
        let key = world.get::<SheetKey>(self.root)?;
        let snap = physics::snap_index(world, self.root)?;
        let visible = *order(&key.props).get(snap)?;
        key.props
            .detents
            .iter()
            .position(|d| (d.clamp(0.0, key.props.size) - visible).abs() < 1e-3)
    }

    /// Move to detent `index` of [`SheetProps::detents`] with the sheet's
    /// spring. Returns false when there is no such detent.
    pub fn open_to(self, world: &mut World, index: usize) -> bool {
        let Some(key) = world.get::<SheetKey>(self.root).cloned() else {
            return false;
        };
        let Some(visible) = key.props.detents.get(index).copied() else {
            return false;
        };
        let visible = visible.clamp(0.0, key.props.size);
        let Some(snap) = order(&key.props)
            .iter()
            .position(|v| (v - visible).abs() < 1e-3)
        else {
            return false;
        };
        physics::snap_to(world, self.root, snap)
    }

    /// Despawn the sheet and its content.
    pub fn unmount(self, world: &mut World) -> Result<(), UiError> {
        if !world.has::<SheetKey>(self.root) {
            return Err(UiError::Stale);
        }
        despawn(world, self.root);
        Ok(())
    }
}
