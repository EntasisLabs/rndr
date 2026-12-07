//! Opt-in style ownership. Only attached UiStyle entities are resolved.
use crate::tokens::*;
use rndr_core::motion::MotionSettings;
use rndr_core::*;
use std::time::Duration;

/// Explicit colors, including transparent, are distinct from semantic tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiColor {
    /// Semantic theme lookup.
    Token(Token),
    /// Authored sRGB/straight-alpha override, no contrast guarantee.
    Explicit(Color),
}
impl From<Token> for UiColor {
    fn from(token: Token) -> Self {
        Self::Token(token)
    }
}
impl UiColor {
    /// Resolve without substituting explicit transparent colors.
    pub fn resolve(self, theme: &UiTheme) -> Color {
        match self {
            Self::Token(t) => theme.color(t),
            Self::Explicit(c) => c,
        }
    }
}
/// Semantic corner sizes, in logical points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    /// Square.
    Square,
    /// Compact 4.
    Compact,
    /// Control 6.
    Control,
    /// Control face 5: one-point inset from a six-point border.
    ControlFace,
    /// Focus gap 8: two-point inset from a ten-point focus ring.
    FocusGap,
    /// Focus ring 10: one focus width outside the focus gap.
    FocusRing,
    /// Content group 8.
    Group,
    /// Overlay 10.
    Overlay,
}
impl Corner {
    /// Logical points.
    pub fn points(self) -> f32 {
        match self {
            Self::Square => 0.0,
            Self::Compact => 4.0,
            Self::Control => 6.0,
            Self::ControlFace => 5.0,
            Self::FocusGap => 8.0,
            Self::FocusRing => 10.0,
            Self::Group => 8.0,
            Self::Overlay => 10.0,
        }
    }
}

/// Surface hierarchy. A dialog's scrim belongs behind the dialog, not on its face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elevation {
    /// Window or navigation base, without an edge.
    Canvas,
    /// Content group with a hairline, no shadow.
    Content,
    /// Floating menu, tooltip, or palette.
    Overlay,
    /// Modal face with a separate backdrop scrim.
    Dialog,
}
impl Elevation {
    /// The opaque face; frost is a separate, explicit choice.
    pub fn fill(self) -> Token {
        match self {
            Self::Canvas => Token::Canvas,
            Self::Content => Token::Content,
            Self::Overlay | Self::Dialog => Token::Overlay,
        }
    }
    /// Decorative edge. Interactive boundaries use StrongStroke instead.
    pub fn border(self, theme: &UiTheme) -> Option<Border> {
        (self != Self::Canvas).then(|| Border {
            color: theme.color(Token::SubtleStroke),
            width: 1.0,
        })
    }
    /// Protection against busy content behind floating surfaces only.
    pub fn shadow(self, theme: &UiTheme) -> Option<Shadow> {
        matches!(self, Self::Overlay | Self::Dialog).then(|| {
            Shadow::drop(
                4.0,
                12.0,
                Color::rgba(
                    0.0,
                    0.0,
                    0.0,
                    if theme.appearance == Appearance::Dark {
                        0.28
                    } else {
                        0.08
                    },
                ),
            )
        })
    }
    /// Two-layer lift for passive floating cards (hover cards, toasts): a
    /// tight contact edge under a soft, wider shadow.
    pub(crate) fn floating_shadows(self, theme: &UiTheme) -> Vec<Shadow> {
        let dark = theme.appearance == Appearance::Dark;
        let alpha = |light: f32, deep: f32| if dark { deep } else { light };
        vec![
            Shadow::drop(1.0, 3.0, Color::rgba(0.0, 0.0, 0.0, alpha(0.08, 0.30))),
            Shadow::drop(10.0, 28.0, Color::rgba(0.0, 0.0, 0.0, alpha(0.14, 0.40))),
        ]
    }
    /// Height above the surface below, in points, when lit by the scene
    /// light: overlays float at 12, dialogs at 24. `None` for flat surfaces.
    pub fn height(self) -> Option<f32> {
        match self {
            Self::Canvas | Self::Content => None,
            Self::Overlay => Some(12.0),
            Self::Dialog => Some(24.0),
        }
    }
    /// The scrim drawn as a shadow spread far past the window, beneath the
    /// face and its own shadow.
    pub(crate) fn backdrop(self, theme: &UiTheme) -> Option<Shadow> {
        self.scrim(theme).map(|color| Shadow {
            offset: [0.0, 0.0],
            blur: 0.0,
            spread: 4096.0,
            color,
            inset: false,
        })
    }
    /// Paint on the modal backdrop, beneath the face.
    pub fn scrim(self, theme: &UiTheme) -> Option<Color> {
        (self == Self::Dialog).then(|| {
            Color::rgba(
                0.0,
                0.0,
                0.0,
                if theme.appearance == Appearance::Dark {
                    0.40
                } else {
                    0.16
                },
            )
        })
    }
}

/// Optional frost for a menu, palette, tooltip, toast, or other popover.
///
/// The default is opaque with a small overlay shadow. [`Self::frost`]
/// blurs pixels the app has already drawn behind the popup and adds a drop
/// shadow. It does not blur the desktop. That remains [`rndr_core::Backdrop`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayChrome {
    /// Backdrop-blur sigma in logical points. `None`, zero, and non-finite
    /// values draw no blur.
    pub blur: Option<f32>,
    /// Drop shadow under the popup.
    pub shadow: bool,
}

impl Default for OverlayChrome {
    fn default() -> Self {
        Self {
            blur: None,
            shadow: true,
        }
    }
}
impl OverlayChrome {
    /// Twenty-point backdrop blur and a drop shadow.
    pub fn frost() -> Self {
        Self {
            blur: Some(20.0),
            shadow: true,
        }
    }
}

/// App-wide frost for every popover that did not choose its own blur
/// ([`OverlayChrome::blur`] is `None`): menus, palettes, selects, tooltips
/// and toasts. The sigma is in logical points. It shows only where the
/// app's [`crate::Token::Overlay`] fill is translucent. High contrast and
/// [`Transparency::Reduced`] ignore it. Popovers pick it up when they open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayFrost(pub f32);

/// Which corner radius a control should take from the theme.
///
/// The numbers are [`Corner`]'s. [`RadiusScale`] can replace them for one app
/// without inventing a second scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadiusRole {
    /// Buttons and other controls. [`Corner::Control`].
    Control,
    /// Text fields and steppers. [`Corner::Control`] unless a scale says otherwise.
    Input,
    /// Menus, palettes, tooltips, toasts, and other popovers. 10 points.
    Overlay,
    /// Cards and grouped surfaces. [`Corner::Group`].
    Card,
    /// Chips and other compact tags. [`Corner::Compact`].
    Chip,
}

/// Corner radii in logical points. Absent from the world, [`Corner`] is used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadiusScale {
    /// [`RadiusRole::Control`].
    pub control: f32,
    /// [`RadiusRole::Input`].
    pub input: f32,
    /// [`RadiusRole::Overlay`].
    pub overlay: f32,
    /// [`RadiusRole::Card`].
    pub card: f32,
    /// [`RadiusRole::Chip`].
    pub chip: f32,
}

impl Default for RadiusScale {
    fn default() -> Self {
        Self {
            control: Corner::Control.points(),
            input: Corner::Control.points(),
            overlay: Corner::Overlay.points(),
            card: Corner::Group.points(),
            chip: Corner::Compact.points(),
        }
    }
}

impl RadiusScale {
    /// Points for one role. Non-finite values fall back to the built-in corner.
    pub fn of(self, role: RadiusRole) -> f32 {
        let value = match role {
            RadiusRole::Control => self.control,
            RadiusRole::Input => self.input,
            RadiusRole::Overlay => self.overlay,
            RadiusRole::Card => self.card,
            RadiusRole::Chip => self.chip,
        };
        if value.is_finite() && value >= 0.0 {
            value
        } else {
            RadiusScale::default().of(role)
        }
    }

    fn corner(self, corner: Corner, focus_width: f32, input: bool) -> f32 {
        let control = if input {
            self.of(RadiusRole::Input)
        } else {
            self.of(RadiusRole::Control)
        };
        match corner {
            Corner::Square => 0.0,
            Corner::Compact => self.of(RadiusRole::Chip),
            Corner::Control => control,
            Corner::ControlFace => (control - 1.0).max(0.0),
            Corner::FocusGap => control + focus_width,
            Corner::FocusRing => control + focus_width * 2.0,
            Corner::Group => self.of(RadiusRole::Card),
            Corner::Overlay => self.of(RadiusRole::Overlay),
        }
    }
}

impl UiTheme {
    /// Radius for `role`, before a [`RadiusScale`] resource replaces it.
    pub fn radius(&self, role: RadiusRole) -> f32 {
        RadiusScale::default().of(role)
    }

    /// Hover and press color ease. Reduced motion snaps this to zero.
    pub fn interaction_duration(&self) -> Duration {
        Duration::from_millis(120)
    }
}

/// Sets the shared duration for control feedback, such as hover fills and
/// switch thumb travel. Absent, or with a zero duration, changes snap. [`crate::UiPlugin`] installs the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InteractionMotion {
    /// Ease length. Zero snaps.
    pub duration: Duration,
}

impl Default for InteractionMotion {
    fn default() -> Self {
        Self {
            duration: Duration::from_millis(120),
        }
    }
}

impl InteractionMotion {
    /// Settle control feedback on the frame the state changes.
    pub const fn snap() -> Self {
        Self {
            duration: Duration::ZERO,
        }
    }
}

/// Marks a field whose [`Corner::Control`] radius is [`RadiusRole::Input`].
pub(crate) struct UseInputRadius;
impl Component for UseInputRadius {}

#[derive(Clone, Copy)]
struct FillFade {
    from: Color,
    to: Color,
    start: Duration,
}
impl Component for FillFade {}

struct ManagedRound;
impl Component for ManagedRound {}

/// Whether keyboard focus rings should draw now. Pointer focus hides them
/// until the next key; text entry keeps its ring and does not ask.
pub(crate) fn focus_visible(world: &rndr_core::World) -> bool {
    world
        .resource::<rndr_core::FocusVisible>()
        .is_none_or(|v| v.0)
}

/// Keyboard focus ring. Width is [`UiTheme::focus_width`]; ink is [`Token::Focus`].
pub(crate) fn keyboard_focus_ring(theme: &UiTheme) -> Border {
    Border {
        color: theme.color(Token::Focus),
        width: theme.focus_width(),
    }
}

/// Apply or clear [`OverlayChrome`] on `entity`, as menus do: the app's
/// [`OverlayFrost`] unless `chrome` chose its own blur, none under high
/// contrast or [`Transparency::Reduced`], and the overlay edge and shadow.
/// Call it every frame the surface shows, so theme changes reach it.
pub fn paint_overlay(world: &mut World, entity: Entity, chrome: OverlayChrome) {
    let frost = world.resource::<OverlayFrost>().map(|f| f.0).filter(|_| {
        world
            .resource::<UiTheme>()
            .is_none_or(|t| t.contrast != Contrast::High)
            && world.resource::<Transparency>() != Some(&Transparency::Reduced)
    });
    match chrome.blur.or(frost) {
        Some(sigma) if sigma.is_finite() && sigma > 0.0 => {
            world.insert(entity, BackdropBlur(sigma));
        }
        _ => {
            world.remove::<BackdropBlur>(entity);
        }
    }
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    if let Some(edge) = Elevation::Overlay.border(&theme) {
        world.insert(entity, edge);
    }
    let shadows = chrome
        .shadow
        .then(|| Elevation::Overlay.shadow(&theme))
        .flatten()
        .map(|s| vec![s]);
    lift(world, entity, Elevation::Overlay, shadows, &theme);
}

/// Marks a light-driven height the UI set, so switching back to authored
/// shadows removes it without touching an app's own `light::Elevation`.
struct LitByTheme;
impl Component for LitByTheme {}

/// Give a floating surface its shadow: the `authored` list, or, under
/// [`SurfaceLighting::Scene`], the elevation's height so the scene light
/// casts it. `None` clears both.
pub(crate) fn lift(
    world: &mut World,
    entity: Entity,
    elevation: Elevation,
    authored: Option<Vec<Shadow>>,
    theme: &UiTheme,
) {
    let scene = theme.lighting == SurfaceLighting::Scene && theme.contrast != Contrast::High;
    let height = authored
        .as_ref()
        .and_then(|_| elevation.height())
        .filter(|_| scene);
    match height {
        Some(h) => {
            world.remove::<Shadows>(entity);
            world.insert(entity, rndr_core::light::Elevation(h));
            world.insert(entity, LitByTheme);
        }
        None => {
            if world.has::<LitByTheme>(entity) {
                world.remove::<LitByTheme>(entity);
                world.remove::<rndr_core::light::Elevation>(entity);
            }
            match authored {
                Some(list) => world.insert(entity, Shadows(list)),
                None => {
                    world.remove::<Shadows>(entity);
                }
            }
        }
    }
}
/// Paint selection for an ordinary layout surface. Attach it as a component, or
/// set it through a surface/toolbar handle. It never changes child interaction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceAppearance {
    /// Opaque theme fill, including when the supplied token is translucent.
    Solid(UiColor),
    /// Shared optical material plus an opaque fallback for reduced transparency.
    Glass {
        /// Optical settings; no widget-specific shader is involved.
        material: Material,
        /// Fill resolved from the current theme when glass is disabled.
        fallback: UiColor,
    },
}
impl Component for SurfaceAppearance {}
impl SurfaceAppearance {
    /// Choose the shared glass path with an opaque fallback.
    pub fn glass(material: Material, fallback: impl Into<UiColor>) -> Self {
        Self::Glass {
            material,
            fallback: fallback.into(),
        }
    }
}

/// App-owned transparency preference. High-contrast themes always use the
/// solid fallback, irrespective of this preference. Absent means enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transparency {
    /// Allow optical surfaces.
    Enabled,
    /// Use each optical surface's opaque fallback.
    Reduced,
}

/// Semantic recipe on existing primitives. Authored primitive values win.
/// Use Explicit within this component for an override of a semantic recipe.
/// Removing UiStyle releases/restores only still-owned values on the next Layout.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiStyle {
    /// Optional background (absence is not transparent).
    pub background: Option<UiColor>,
    /// Optional Label foreground.
    pub foreground: Option<UiColor>,
    /// Optional font/type role.
    pub typography: Option<Typography>,
    /// Optional padding; pre-existing nonzero padding wins.
    pub padding: Option<Space>,
    /// Optional gap; pre-existing nonzero gap wins.
    pub gap: Option<Space>,
    /// Optional corner radius; pre-existing Radius wins.
    pub corner: Option<Corner>,
}
impl Component for UiStyle {}

/// Lower-precedence component recipe. App UiStyle overrides survive recipe updates.
#[derive(Clone, Debug, Default)]
pub struct UiRecipe(pub UiStyle);
impl Component for UiRecipe {}
impl UiStyle {
    /// Readable source/editor surface on core's existing Editor + Label.
    /// Only styling is owned here: buffer, caret, input, selection and history
    /// remain with core. Native IME/selection appearance still needs OS review.
    pub fn editor() -> Self {
        Self {
            background: Some(Token::Content.into()),
            foreground: Some(Token::Text.into()),
            typography: Some(Typography::Code),
            padding: Some(Space::X8),
            corner: Some(Corner::Control),
            ..Self::default()
        }
    }

    /// Local, theme-paired ink backing for a label or icon on a busy surface.
    /// Apply to a foreground node, not to the optical surface itself. Uses
    /// content colors rather than blurring or darkening the entire panel.
    pub fn foreground_backing() -> Self {
        Self {
            background: Some(Token::Content.into()),
            foreground: Some(Token::Text.into()),
            padding: Some(Space::X4),
            corner: Some(Corner::Control),
            ..Self::default()
        }
    }

    fn over(self, recipe: Self) -> Self {
        Self {
            background: self.background.or(recipe.background),
            foreground: self.foreground.or(recipe.foreground),
            typography: self.typography.or(recipe.typography),
            padding: self.padding.or(recipe.padding),
            gap: self.gap.or(recipe.gap),
            corner: self.corner.or(recipe.corner),
        }
    }
}

#[derive(Clone)]
struct Slot<T> {
    baseline: Option<T>,
    last: Option<T>,
    blocked: bool,
    observed: bool,
}
impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            baseline: None,
            last: None,
            blocked: false,
            observed: false,
        }
    }
}
impl<T: Clone + PartialEq> Slot<T> {
    // None means no write. Some(None) means remove the owned primitive.
    fn resolve(
        &mut self,
        current: Option<T>,
        desired: Option<T>,
        preserve: bool,
    ) -> Option<Option<T>> {
        if desired.is_none() {
            let restore = self
                .last
                .as_ref()
                .is_some_and(|last| current.as_ref() == Some(last));
            let baseline = self.baseline.clone();
            *self = Self::default();
            return if restore { Some(baseline) } else { None };
        }
        if !self.observed {
            self.observed = true;
            self.baseline = current.clone();
            self.blocked = preserve && current.is_some();
        }
        if let Some(last) = &self.last {
            if current.as_ref() != Some(last) {
                self.blocked = true;
                self.last = None;
            }
        }
        if self.blocked {
            return None;
        }
        if let Some(desired) = desired {
            self.last = Some(desired.clone());
            if current.as_ref() == Some(&desired) {
                None
            } else {
                Some(Some(desired))
            }
        } else if self.last.take().is_some() {
            Some(self.baseline.clone())
        } else {
            None
        }
    }
}
#[derive(Clone, Default)]
struct Managed {
    background: Slot<Color>,
    material: Slot<Material>,
    foreground: Slot<Color>,
    text: Slot<TextStyle>,
    padding: Slot<f32>,
    gap: Slot<f32>,
    corner: Slot<f32>,
}
impl Component for Managed {}

fn surface_paint(
    world: &World,
    entity: Entity,
    theme: &UiTheme,
    background: Option<UiColor>,
    managed: &Managed,
    current: Option<Color>,
) -> (Option<Color>, Option<Material>) {
    let background = background.map(|c| c.resolve(theme));
    let material = world.get::<Material>(entity).copied();
    let authored_material =
        managed.material.blocked || material.is_some() && material != managed.material.last;
    match world.get::<SurfaceAppearance>(entity).copied() {
        None => (background, None),
        // A raw Material takes over the paint pair; do not cover it with a
        // recipe or remove it on a subsequent policy transition.
        Some(_) if authored_material => (None, None),
        Some(SurfaceAppearance::Solid(fill)) => (Some(fill.resolve(theme).with_alpha(1.0)), None),
        Some(SurfaceAppearance::Glass { material, fallback }) => {
            if theme.contrast == Contrast::High
                || world.resource::<Transparency>() == Some(&Transparency::Reduced)
            {
                return (Some(fallback.resolve(theme).with_alpha(1.0)), None);
            }
            let mut slot = managed.background.clone();
            let fill = slot
                .resolve(current, Some(Color::TRANSPARENT), true)
                .unwrap_or(current);
            // Do not run an optical pass behind an authored opaque fill.
            (
                Some(Color::TRANSPARENT),
                fill.is_none_or(|c| c.a < 1.0).then_some(material),
            )
        }
    }
}

/// Whether `entity`'s [`SurfaceAppearance`] currently draws glass rather than
/// its opaque fallback: not high contrast and transparency not reduced.
pub(crate) fn glass_active(world: &World, entity: Entity, theme: &UiTheme) -> bool {
    matches!(
        world.get::<SurfaceAppearance>(entity),
        Some(SurfaceAppearance::Glass { .. })
    ) && theme.contrast != Contrast::High
        && world.resource::<Transparency>() != Some(&Transparency::Reduced)
}

/// Preview control host-plane inheritance with the same ownership/cascade
/// as the style pass, including in-place appearance and theme updates.
pub(crate) fn background_at(world: &World, entity: Entity, theme: &UiTheme) -> Option<Color> {
    let background = world
        .get::<UiStyle>(entity)
        .and_then(|s| s.background)
        .or_else(|| world.get::<UiRecipe>(entity).and_then(|s| s.0.background));
    let current = world
        .get::<FillFade>(entity)
        .map(|fade| fade.to)
        .or_else(|| world.get::<Color>(entity).copied());
    let mut managed = world.get::<Managed>(entity).cloned().unwrap_or_default();
    let (desired, _) = surface_paint(world, entity, theme, background, &managed, current);
    managed
        .background
        .resolve(current, desired, true)
        .unwrap_or(current)
}

/// Resolve all owned properties before hierarchy measurement and paint.
/// Repeated installation adds no systems; arbitrary app-owned entities are untouched.
pub fn resolve_styles(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let mut entities = world.entities_with::<UiStyle>();
    for entity in world.entities_with::<UiRecipe>() {
        if !entities.contains(&entity) {
            entities.push(entity);
        }
    }
    for entity in world
        .entities_with::<SurfaceAppearance>()
        .into_iter()
        .chain(world.entities_with::<Managed>())
    {
        if !entities.contains(&entity) {
            entities.push(entity);
        }
    }
    resolve_entities(world, &theme, entities);
}

// Viewport-born content can be created after the normal Layout style pass, or
// during scroll hit-geometry refresh. Resolve only that bounded subtree using
// the exact same property-ownership rules; never rescan unrelated UI per list.
pub(crate) fn resolve_subtree_styles(world: &mut World, root: Entity) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let mut entities = Vec::new();
    let mut pending = vec![root];
    while let Some(e) = pending.pop() {
        if world.has::<UiStyle>(e)
            || world.has::<UiRecipe>(e)
            || world.has::<SurfaceAppearance>(e)
            || world.has::<Managed>(e)
        {
            entities.push(e);
        }
        pending.extend(children_of(world, e));
    }
    resolve_entities(world, &theme, entities);
}
fn resolve_entities(world: &mut World, theme: &UiTheme, entities: Vec<Entity>) {
    for entity in entities {
        let surface = world.has::<SurfaceAppearance>(entity);
        let attached = surface || world.has::<UiStyle>(entity) || world.has::<UiRecipe>(entity);
        let recipe = world
            .get::<UiRecipe>(entity)
            .map(|r| r.0.clone())
            .unwrap_or_default();
        let style = world
            .get::<UiStyle>(entity)
            .cloned()
            .unwrap_or_default()
            .over(recipe);
        let mut managed = world.get::<Managed>(entity).cloned().unwrap_or_default();
        let presented = world.get::<Color>(entity).copied();
        let current = world
            .get::<FillFade>(entity)
            .map(|fade| fade.to)
            .or(presented);
        let (fill, material) =
            surface_paint(world, entity, theme, style.background, &managed, current);
        if let Some(value) =
            managed
                .material
                .resolve(world.get::<Material>(entity).copied(), material, true)
        {
            if let Some(value) = value {
                world.insert(entity, value);
            } else {
                world.remove::<Material>(entity);
            }
        }
        if let Some(value) = managed.background.resolve(current, fill, true) {
            match value {
                Some(target) if surface => {
                    world.remove::<FillFade>(entity);
                    world.insert(entity, target);
                }
                Some(target) => present_fill(world, entity, presented, target),
                None => {
                    world.remove::<FillFade>(entity);
                    world.remove::<Color>(entity);
                }
            }
        } else {
            advance_fill(world, entity);
        }
        if world.has::<Label>(entity) {
            if let Some(value) = managed.foreground.resolve(
                world.get::<Label>(entity).and_then(|l| l.color),
                style.foreground.map(|v| v.resolve(theme)),
                true,
            ) {
                world.get_mut::<Label>(entity).unwrap().color = value;
            }
        }
        if let Some(value) = managed.text.resolve(
            world.get::<TextStyle>(entity).cloned(),
            style.typography.map(|t| theme.typography(t)),
            true,
        ) {
            if let Some(value) = value {
                world.insert(entity, value);
            } else {
                world.remove::<TextStyle>(entity);
            }
        }
        if let Some(layout) = world.get::<Layout>(entity).copied() {
            let padding = if layout.padding == 0.0 && managed.padding.last.is_none() {
                None
            } else {
                Some(layout.padding)
            };
            if let Some(value) =
                managed
                    .padding
                    .resolve(padding, style.padding.map(|s| theme.space(s)), true)
            {
                world.get_mut::<Layout>(entity).unwrap().padding = value.unwrap_or(0.0);
            }
            let gap = if layout.gap == 0.0 && managed.gap.last.is_none() {
                None
            } else {
                Some(layout.gap)
            };
            if let Some(value) = managed
                .gap
                .resolve(gap, style.gap.map(|s| theme.space(s)), true)
            {
                world.get_mut::<Layout>(entity).unwrap().gap = value.unwrap_or(0.0);
            }
        }
        let scale = world.resource::<RadiusScale>().copied().unwrap_or_default();
        let input = world.has::<UseInputRadius>(entity);
        if let Some(value) = managed.corner.resolve(
            world.get::<Radius>(entity).map(|r| r.0),
            style
                .corner
                .or(surface.then_some(Corner::Group))
                .map(|corner| scale.corner(corner, theme.focus_width(), input)),
            true,
        ) {
            if let Some(value) = value {
                world.insert(entity, Radius(value));
                mask_round(world, entity, value);
            } else {
                world.remove::<Radius>(entity);
                clear_mask(world, entity);
            }
        }
        if attached {
            world.insert(entity, managed);
        } else {
            world.remove::<Managed>(entity);
        }
    }
}

/// Detach the semantic recipe and release owned primitives immediately.
/// Caller takeovers are never rolled back. Does not remove layout/label/content.
pub fn detach_style(world: &mut World, entity: Entity) {
    world.remove::<UiStyle>(entity);
    world.remove::<UiRecipe>(entity);
    world.remove::<SurfaceAppearance>(entity);
    // Resolve this entity only by releasing all properties, without re-theming others.
    let Some(mut m) = world.get::<Managed>(entity).cloned() else {
        return;
    };
    if let Some(value) = m
        .material
        .resolve(world.get::<Material>(entity).copied(), None, true)
    {
        if let Some(value) = value {
            world.insert(entity, value);
        } else {
            world.remove::<Material>(entity);
        }
    }
    if let Some(v) = m
        .background
        .resolve(world.get::<Color>(entity).copied(), None, true)
    {
        world.remove::<FillFade>(entity);
        if let Some(v) = v {
            world.insert(entity, v);
        } else {
            world.remove::<Color>(entity);
        }
    }
    if let Some(v) =
        m.foreground
            .resolve(world.get::<Label>(entity).and_then(|l| l.color), None, true)
    {
        if let Some(l) = world.get_mut::<Label>(entity) {
            l.color = v;
        }
    }
    if let Some(v) = m
        .text
        .resolve(world.get::<TextStyle>(entity).cloned(), None, true)
    {
        if let Some(v) = v {
            world.insert(entity, v);
        } else {
            world.remove::<TextStyle>(entity);
        }
    }
    if let Some(v) = m
        .corner
        .resolve(world.get::<Radius>(entity).map(|r| r.0), None, true)
    {
        if let Some(v) = v {
            world.insert(entity, Radius(v));
            mask_round(world, entity, v);
        } else {
            world.remove::<Radius>(entity);
            clear_mask(world, entity);
        }
    }
    if let Some(layout) = world.get::<Layout>(entity).copied() {
        if let Some(v) = m.padding.resolve(Some(layout.padding), None, true) {
            world.get_mut::<Layout>(entity).unwrap().padding = v.unwrap_or(0.0);
        }
        if let Some(v) = m.gap.resolve(Some(layout.gap), None, true) {
            world.get_mut::<Layout>(entity).unwrap().gap = v.unwrap_or(0.0);
        }
    }
    world.remove::<Managed>(entity);
}

fn radii_duration(world: &World) -> Duration {
    world
        .resource::<InteractionMotion>()
        .map(|motion| motion.duration)
        .or_else(|| {
            world
                .resource::<UiTheme>()
                .map(|theme| theme.interaction_duration())
        })
        .unwrap_or_else(|| UiTheme::default().interaction_duration())
}

pub(crate) fn interaction_duration(world: &World) -> Option<Duration> {
    let reduced = world
        .resource::<MotionSettings>()
        .is_some_and(|settings| settings.reduced_motion)
        || system_appearance(world).reduced_motion;
    let duration = world.resource::<InteractionMotion>()?.duration;
    (!reduced
        && !duration.is_zero()
        && world
            .resource::<Time>()
            .is_some_and(|time| !time.delta.is_zero()))
    .then_some(duration)
}

fn present_fill(world: &mut World, entity: Entity, presented: Option<Color>, target: Color) {
    let Some(from) = presented.filter(|color| *color != target) else {
        world.remove::<FillFade>(entity);
        world.insert(entity, target);
        return;
    };
    if interaction_duration(world).is_none() {
        world.remove::<FillFade>(entity);
        world.insert(entity, target);
        return;
    }
    let time = world.resource::<Time>().copied().unwrap_or_default();
    let start = time.now.saturating_sub(time.delta);
    let color = sample_fill(from, target, start, time.now, radii_duration(world));
    if color == target {
        world.remove::<FillFade>(entity);
        world.insert(entity, target);
    } else {
        world.insert(
            entity,
            FillFade {
                from,
                to: target,
                start,
            },
        );
        world.insert(entity, color);
    }
}

fn advance_fill(world: &mut World, entity: Entity) {
    let Some(fade) = world.get::<FillFade>(entity).copied() else {
        return;
    };
    if interaction_duration(world).is_none() {
        world.remove::<FillFade>(entity);
        world.insert(entity, fade.to);
        return;
    }
    let time = world.resource::<Time>().copied().unwrap_or_default();
    let color = sample_fill(
        fade.from,
        fade.to,
        fade.start,
        time.now,
        radii_duration(world),
    );
    if color == fade.to {
        world.remove::<FillFade>(entity);
        world.insert(entity, fade.to);
    } else {
        world.insert(entity, color);
    }
}

fn sample_fill(
    from: Color,
    to: Color,
    start: Duration,
    now: Duration,
    duration: Duration,
) -> Color {
    if duration.is_zero() {
        return to;
    }
    let elapsed = now.saturating_sub(start).as_secs_f32();
    let t = ease_out_cubic(elapsed / duration.as_secs_f32());
    if t >= 1.0 {
        to
    } else {
        mix_color(from, to, t)
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        1.0
    };
    1.0 - (1.0 - t).powi(3)
}

fn mix_color(from: Color, to: Color, t: f32) -> Color {
    Color::rgba(
        from.r + (to.r - from.r) * t,
        from.g + (to.g - from.g) * t,
        from.b + (to.b - from.b) * t,
        from.a + (to.a - from.a) * t,
    )
}

fn mask_round(world: &mut World, entity: Entity, radius: f32) {
    if radius > 0.0 && (!world.has::<ClipRounded>(entity) || world.has::<ManagedRound>(entity)) {
        world.insert(entity, ClipRounded::radius(radius));
        world.insert(entity, ManagedRound);
    } else if radius <= 0.0 {
        clear_mask(world, entity);
    }
}

fn clear_mask(world: &mut World, entity: Entity) {
    if world.has::<ManagedRound>(entity) {
        world.remove::<ClipRounded>(entity);
        world.remove::<ManagedRound>(entity);
    }
}
