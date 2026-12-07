//! Feedback: progress bars and rings, spinners, and loading skeletons. Each
//! reads its colours from the theme every frame, so they sit on solid and
//! glass surfaces alike; progress can take a colour of its own instead of
//! the accent. Value changes and busy loops go through the motion
//! runtime: values ease with the interaction duration, loops hold still under
//! reduced motion. A skeleton's shimmer is the built-in `fx::Shimmer`, hidden
//! under reduced motion.
use super::*;

/// A determinate or busy progress bar that fills its parent's width.
pub struct ProgressBar;
/// A circular determinate or busy progress indicator.
pub struct ProgressRing;
/// A busy indicator: a rotating arc.
pub struct Spinner;
/// A shimmering placeholder block for content that is still loading.
pub struct Skeleton;

/// Retained feedback widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeedbackHandle {
    /// Stable layout root. Progress roots are the accessible progress node.
    pub root: Entity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    Bar,
    Ring,
    Skeleton,
}

#[derive(Clone, Copy)]
struct FeedbackState {
    look: Look,
    /// `0..=1`, or `None` for busy (skeletons are always `None`).
    value: Option<f32>,
    /// Bar fill, ring value arc, or skeleton highlight.
    mark: Entity,
    /// Zero-size child whose X lane presents the ring's sweep (× SWEEP), so
    /// the sweep eases with the motion runtime.
    carrier: Entity,
    /// What the endless loop is playing for: the track width for bars and
    /// skeletons, 1 for a spinning ring. `None` while no loop runs.
    looping: Option<f32>,
    /// Fill or arc colour in place of the theme's accent.
    tint: Option<Color>,
}
impl Component for FeedbackState {}

/// Carrier units per turn of ring sweep.
const SWEEP: f32 = 1000.0;
/// Bar thickness in logical points.
const BAR: f32 = 6.0;
/// Visible arc of a busy ring, in turns.
const BUSY_ARC: f32 = 0.28;

fn bounded(value: Option<f32>) -> Result<Option<f32>, UiError> {
    match value {
        Some(v) if !v.is_finite() => Err(UiError::InvalidProps),
        v => Ok(v.map(|v| v.clamp(0.0, 1.0))),
    }
}

impl ProgressBar {
    /// Mount or reconcile by key. `value` is the fraction done, `0..=1`;
    /// `None` shows a busy bar. `label` names the task for assistive tech.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        label: &str,
        value: Option<f32>,
    ) -> Result<FeedbackHandle, UiError> {
        let value = bounded(value)?;
        if label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let layout = Layout {
            width: Size::Fill,
            height: Size::Px(BAR),
            ..Layout::column()
        };
        let root = mount_feedback(world, parent, id, Family::Progress, Look::Bar, layout)?;
        world.insert(root, Radius(BAR * 0.5));
        world.insert(root, ClipRounded::radius(BAR * 0.5));
        progress_access(world, root, label, value);
        set_value(world, root, value);
        Ok(FeedbackHandle { root })
    }
}

impl ProgressRing {
    /// Mount or reconcile by key. `value` is the fraction done, `0..=1`;
    /// `None` spins. `size` is the diameter in logical points.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        label: &str,
        value: Option<f32>,
        size: f32,
    ) -> Result<FeedbackHandle, UiError> {
        let value = bounded(value)?;
        if label.trim().is_empty() || !size.is_finite() || size <= 0.0 {
            return Err(UiError::InvalidProps);
        }
        let root = mount_feedback(
            world,
            parent,
            id,
            Family::Ring,
            Look::Ring,
            box_size(size, size),
        )?;
        world.insert(root, box_size(size, size));
        progress_access(world, root, label, value);
        set_value(world, root, value);
        Ok(FeedbackHandle { root })
    }
}

impl Spinner {
    /// Mount or reconcile by key: a busy [`ProgressRing`].
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        label: &str,
        size: f32,
    ) -> Result<FeedbackHandle, UiError> {
        ProgressRing::mount(world, parent, id, label, None, size)
    }
}

impl Skeleton {
    /// Mount or reconcile by key: a rounded placeholder `height` points tall.
    /// Not announced; mark the region that is loading as busy instead.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        width: Size,
        height: f32,
    ) -> Result<FeedbackHandle, UiError> {
        if !height.is_finite()
            || height <= 0.0
            || matches!(width, Size::Px(w) if !w.is_finite() || w <= 0.0)
        {
            return Err(UiError::InvalidProps);
        }
        let layout = Layout {
            width,
            height: Size::Px(height),
            ..Layout::column()
        };
        let root = mount_feedback(world, parent, id, Family::Skeleton, Look::Skeleton, layout)?;
        world.insert(root, layout);
        let radius = (height * 0.5).min(8.0);
        world.insert(root, Radius(radius));
        world.insert(root, ClipRounded::radius(radius));
        world.insert(root, CornerSmoothing::CONTINUOUS);
        Ok(FeedbackHandle { root })
    }
}

impl FeedbackHandle {
    fn state(self, world: &World) -> Result<FeedbackState, UiError> {
        let s = world
            .get::<FeedbackState>(self.root)
            .ok_or(UiError::Stale)?;
        (world.has::<Layout>(self.root)
            && slot(world, self.root, s.mark, self.root)
            && slot(world, self.root, s.carrier, self.root))
        .then_some(*s)
        .ok_or(UiError::Stale)
    }
    /// The fraction done, or `None` while busy.
    pub fn value(self, world: &World) -> Result<Option<f32>, UiError> {
        Ok(self.state(world)?.value)
    }
    /// Report progress (`0..=1`) or busy (`None`). Skeletons have no value.
    pub fn set_value(self, world: &mut World, value: Option<f32>) -> Result<(), UiError> {
        let state = self.state(world)?;
        let value = bounded(value)?;
        if state.look == Look::Skeleton {
            return Err(UiError::InvalidProps);
        }
        let name = world
            .get::<Semantics>(self.root)
            .and_then(|s| s.name.clone())
            .unwrap_or_default();
        progress_access(world, self.root, &name, value);
        set_value(world, self.root, value);
        Ok(())
    }
    /// The colour progress is shown in, in place of the theme's accent:
    /// for a value's own meaning, such as a reading in its own colour. A
    /// bar's track takes a faint wash of it too. `None` goes back to the
    /// accent and the neutral track. Skeletons have no progress to tint.
    pub fn set_tint(self, world: &mut World, tint: Option<Color>) -> Result<(), UiError> {
        if self.state(world)?.look == Look::Skeleton {
            return Err(UiError::InvalidProps);
        }
        if let Some(s) = world.get_mut::<FeedbackState>(self.root) {
            s.tint = tint;
        }
        Ok(())
    }
    /// The colour set with [`Self::set_tint`], if any.
    pub fn tint(self, world: &World) -> Result<Option<Color>, UiError> {
        Ok(self.state(world)?.tint)
    }
    /// Remove the widget.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

fn mount_feedback(
    world: &mut World,
    parent: Entity,
    id: UiId,
    family: Family,
    look: Look,
    layout: Layout,
) -> Result<Entity, UiError> {
    if let Some(root) = existing(world, parent, id, family)? {
        (FeedbackHandle { root }).state(world)?;
        return Ok(root);
    }
    let root = root(world, parent, id, family, layout);
    let mark = world.spawn((box_size(0.0, 0.0), absolute(0.0, 0.0)));
    own(world, root, mark, root);
    let carrier = world.spawn((box_size(0.0, 0.0), absolute(0.0, 0.0)));
    world.insert(carrier, Hidden);
    own(world, root, carrier, root);
    world.insert(
        root,
        FeedbackState {
            look,
            value: None,
            mark,
            carrier,
            looping: None,
            tint: None,
        },
    );
    Ok(root)
}

fn set_value(world: &mut World, root: Entity, value: Option<f32>) {
    if let Some(s) = world.get_mut::<FeedbackState>(root) {
        s.value = value;
    }
}

/// Progress node: busy without a value, determinate with one.
fn progress_access(world: &mut World, root: Entity, label: &str, value: Option<f32>) {
    name(world, root, label);
    world.insert(root, AccessMark(AccessRole::ProgressIndicator));
    match value {
        Some(v) => world.insert(
            root,
            NumericAccess {
                value: f64::from(v),
                min: 0.0,
                max: 1.0,
                step: 0.0,
                jump: 0.0,
                horizontal: true,
            },
        ),
        None => {
            world.remove::<NumericAccess>(root);
        }
    }
}

/// Ease `prop` toward `target` with the interaction duration, or jump when
/// interaction motion is off. Unchanged targets keep running.
fn ease(world: &mut World, e: Entity, prop: motion::Prop, target: f32, seconds: Option<f32>) {
    if motion::target(world, e, prop) == Some(target) {
        return;
    }
    match seconds {
        Some(s) if motion::target(world, e, prop).is_some() => motion::animate(
            world,
            e,
            prop,
            target,
            motion::Curve::tween(s, motion::Easing::EaseOut),
        ),
        _ => motion::set(world, e, prop, target),
    }
}

/// Per frame: theme colours, mark geometry and the animation each widget's
/// state calls for.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let ink = theme.color(Token::Text);
    let track = ink.with_alpha(0.14);
    let accent = theme.color(Token::Accent);
    let seconds = crate::style::interaction_duration(world).map(|d| d.as_secs_f32());
    for root in world.entities_with::<FeedbackState>() {
        let Ok(s) = (FeedbackHandle { root }).state(world) else {
            continue;
        };
        let Some(rect) = world.get::<Rect>(root).copied() else {
            continue;
        };
        match s.look {
            Look::Bar => {
                // A tinted bar's track takes a faint wash of its colour, so
                // the bar reads as one thing in that colour.
                world.insert(root, s.tint.map_or(track, |t| t.with_alpha(0.22)));
                world.insert(s.mark, box_size(rect.w, rect.h));
                world.insert(s.mark, Radius(rect.h * 0.5));
                world.insert(s.mark, s.tint.unwrap_or(accent));
                match s.value {
                    Some(v) => {
                        stop_loop(world, root, s.mark, motion::Prop::X);
                        ease(world, s.mark, motion::Prop::X, -(1.0 - v) * rect.w, seconds);
                    }
                    None => {
                        // A segment sweeps across the clipped track.
                        let segment = rect.w * 0.35;
                        world.insert(s.mark, box_size(segment, rect.h));
                        if s.looping != Some(rect.w) {
                            let sweep = motion::Keyframes::new()
                                .jump(-segment)
                                .eased(rect.w, 1.4, motion::Easing::EaseInOut)
                                .forever();
                            motion::play(world, s.mark, motion::Prop::X, &sweep);
                            looping(world, root, Some(rect.w));
                        }
                    }
                }
            }
            Look::Ring => {
                let size = rect.w.min(rect.h);
                let width = (size * 0.12).clamp(1.5, 6.0);
                // Paths composite translucent ink fainter than quads do, so
                // the ring track takes more alpha to match the bar track.
                world.insert(root, ArcStroke::ring(width, ink.with_alpha(0.24)));
                world.insert(s.mark, box_size(rect.w, rect.h));
                let sweep = match s.value {
                    Some(v) => {
                        stop_loop(world, root, s.mark, motion::Prop::Rotate);
                        ease(world, s.carrier, motion::Prop::X, v * SWEEP, seconds);
                        motion::value(world, s.carrier, motion::Prop::X).unwrap_or(v * SWEEP)
                            / SWEEP
                    }
                    None => {
                        if s.looping.is_none() {
                            let spin = motion::Keyframes::new()
                                .jump(0.0)
                                .linear(std::f32::consts::TAU, 0.9)
                                .forever();
                            motion::play(world, s.mark, motion::Prop::Rotate, &spin);
                            looping(world, root, Some(1.0));
                        }
                        BUSY_ARC
                    }
                };
                world.insert(
                    s.mark,
                    ArcStroke {
                        start: 0.0,
                        sweep,
                        width,
                        color: s.tint.unwrap_or(accent),
                    },
                );
            }
            Look::Skeleton => {
                world.insert(root, ink.with_alpha(0.08));
                // The built-in shimmer sweeps across the block; reduced motion
                // hides it and leaves the still block.
                world.insert(root, rndr_core::fx::Shimmer::new(ink).strength(0.10));
                world.insert(s.mark, Hidden);
            }
        }
    }
}

fn looping(world: &mut World, root: Entity, value: Option<f32>) {
    if let Some(s) = world.get_mut::<FeedbackState>(root) {
        s.looping = value;
    }
}

/// End an endless loop when the widget turns determinate.
fn stop_loop(world: &mut World, root: Entity, mark: Entity, prop: motion::Prop) {
    let Some(s) = world.get::<FeedbackState>(root) else {
        return;
    };
    if s.looping.is_some() {
        looping(world, root, None);
        if prop == motion::Prop::Rotate {
            motion::set(world, mark, prop, 0.0);
        }
    }
}
