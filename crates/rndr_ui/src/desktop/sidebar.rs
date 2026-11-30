//! Navigation sidebar: a titled panel of sectioned navigation rows. On glass,
//! selection is a lighter glass pill that glides between rows.
use super::*;
use crate::controls::{ButtonProps, ControlHandle, GlassRow, HostIntent, NavigationMeta};
use crate::SurfaceAppearance;

/// One destination in a [`Sidebar`].
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarItem {
    /// Stable identity, unique within the sidebar.
    pub id: UiId,
    /// Visible text and accessible name.
    pub label: String,
    /// Leading glyph. Not part of the accessible name.
    pub icon: Option<Icon>,
    /// Requested when the row is activated. Selection stays host-owned:
    /// handle the intent, then call [`SidebarHandle::select`].
    pub intent: HostIntent,
}
impl SidebarItem {
    /// A destination with no icon.
    pub fn new(id: UiId, label: impl Into<String>, intent: HostIntent) -> Self {
        Self {
            id,
            label: label.into(),
            icon: None,
            intent,
        }
    }
    /// Leading glyph.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// A group of rows, with an optional heading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarSection {
    /// Small heading above the rows, announced as a heading.
    pub title: Option<String>,
    /// Rows, in order.
    pub items: Vec<SidebarItem>,
}
impl SidebarSection {
    /// Rows without a heading.
    pub fn new(items: Vec<SidebarItem>) -> Self {
        Self { title: None, items }
    }
    /// Rows under a heading.
    pub fn titled(title: impl Into<String>, items: Vec<SidebarItem>) -> Self {
        Self {
            title: Some(title.into()),
            items,
        }
    }
}

/// What a row rebuild depends on: each section's heading and item ids in
/// order, then the footer's item ids.
type Structure = (Vec<(Option<String>, Vec<UiId>)>, Vec<UiId>);

/// Everything a [`Sidebar`] shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarProps {
    /// Header text and the navigation region's accessible name.
    pub title: String,
    /// Sections from the top.
    pub sections: Vec<SidebarSection>,
    /// Rows pinned to the bottom, such as Settings.
    pub footer: Vec<SidebarItem>,
    /// Selected destination, if any.
    pub selected: Option<UiId>,
    /// Width in logical points. Height fills the parent.
    pub width: f32,
    /// Panel appearance. Glass by default, with an opaque navigation fallback.
    pub appearance: SurfaceAppearance,
}
impl SidebarProps {
    /// An empty glass sidebar.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            sections: Vec::new(),
            footer: Vec::new(),
            selected: None,
            width: 220.0,
            appearance: SurfaceAppearance::glass(
                Material::glass().roughness(0.3),
                Token::Navigation,
            ),
        }
    }
    fn items(&self) -> impl Iterator<Item = &SidebarItem> {
        self.sections
            .iter()
            .flat_map(|s| &s.items)
            .chain(&self.footer)
    }
    fn structure(&self) -> Structure {
        (
            self.sections
                .iter()
                .map(|s| (s.title.clone(), s.items.iter().map(|i| i.id).collect()))
                .collect(),
            self.footer.iter().map(|i| i.id).collect(),
        )
    }
    fn validate(&self) -> Result<(), UiError> {
        let mut ids = Vec::new();
        let valid = !self.title.trim().is_empty()
            && self.width.is_finite()
            && self.width > 0.0
            && self.items().all(|i| {
                let fresh = !ids.contains(&i.id);
                ids.push(i.id);
                fresh && !i.label.trim().is_empty()
            })
            && self.selected.is_none_or(|s| ids.contains(&s))
            && self
                .sections
                .iter()
                .all(|s| s.title.as_ref().is_none_or(|t| !t.trim().is_empty()));
        valid.then_some(()).ok_or(UiError::InvalidProps)
    }
}

/// A navigation sidebar: a header, sections of [`crate::controls::NavigationRow`]s and
/// footer rows, on a glass panel by default. Rows keep their focus, keyboard
/// and accessibility behaviour; activation requests the item's intent.
pub struct Sidebar;

/// Retained sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarHandle {
    /// Stable layout root; the navigation region.
    pub root: Entity,
}

#[derive(Clone)]
struct SidebarState {
    props: SidebarProps,
    title: Entity,
    /// Fills the space under the title; holds `under` then `list`.
    body: Entity,
    /// Absolute layer below the rows, holding the pill. Absolute children
    /// paint after in-flow ones, so both layers are absolute and paint in
    /// child order: pill first.
    under: Entity,
    /// Absolute layer with the sections, spacer and footer.
    list: Entity,
    pill: Entity,
    /// Owned section, spacer and footer containers, rebuilt when the
    /// section or item structure changes.
    built: Vec<Entity>,
    rows: Vec<(UiId, Entity, ControlHandle)>,
}
impl Component for SidebarState {}

impl Sidebar {
    /// Mount or reconcile by key. Labels, icons, intents and selection update
    /// in place; a change to which items exist, or their order, rebuilds the
    /// rows (focus on a removed row is lost).
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: SidebarProps,
    ) -> Result<SidebarHandle, UiError> {
        props.validate()?;
        let root = match existing(world, parent, id, Family::Sidebar)? {
            Some(root) => {
                (SidebarHandle { root }).state(world)?;
                root
            }
            None => build(world, parent, id, &props)?,
        };
        let handle = SidebarHandle { root };
        let state = handle.state(world)?;
        if state.props.structure() != props.structure() {
            rebuild(world, root, &props)?;
        }
        let state = world.get_mut::<SidebarState>(root).ok_or(UiError::Stale)?;
        state.props = props.clone();
        world.insert(root, props.appearance);
        world.get_mut::<Layout>(root).ok_or(UiError::Stale)?.width = Size::Px(props.width);
        world
            .get_mut::<Label>(state_title(world, root)?)
            .unwrap()
            .text = props.title.clone();
        name(world, root, &props.title);
        apply_rows(world, root)?;
        Ok(handle)
    }
}

impl SidebarHandle {
    fn state(self, world: &World) -> Result<SidebarState, UiError> {
        let s = world.get::<SidebarState>(self.root).ok_or(UiError::Stale)?;
        let valid = world.has::<Layout>(self.root)
            && slot(world, self.root, s.title, self.root)
            && slot(world, self.root, s.body, self.root)
            && slot(world, self.root, s.under, s.body)
            && slot(world, self.root, s.list, s.body)
            && slot(world, self.root, s.pill, s.under)
            && s.rows.iter().all(|(_, _, row)| world.is_alive(row.root));
        valid.then(|| s.clone()).ok_or(UiError::Stale)
    }
    /// The selected destination.
    pub fn selected(self, world: &World) -> Result<Option<UiId>, UiError> {
        Ok(self.state(world)?.props.selected)
    }
    /// Select a destination, or none. On glass the pill glides to it.
    pub fn select(self, world: &mut World, id: Option<UiId>) -> Result<(), UiError> {
        let state = self.state(world)?;
        if id.is_some_and(|id| !state.rows.iter().any(|(r, ..)| *r == id)) {
            return Err(UiError::InvalidProps);
        }
        world
            .get_mut::<SidebarState>(self.root)
            .unwrap()
            .props
            .selected = id;
        apply_rows(world, self.root)
    }
    /// The row entity for a destination: focus it, or read its rect.
    pub fn row(self, world: &World, id: UiId) -> Result<Option<Entity>, UiError> {
        Ok(self
            .state(world)?
            .rows
            .iter()
            .find(|(r, ..)| *r == id)
            .map(|(_, _, row)| row.root))
    }
    /// Remove the sidebar and its rows.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

fn state_title(world: &World, root: Entity) -> Result<Entity, UiError> {
    world
        .get::<SidebarState>(root)
        .map(|s| s.title)
        .ok_or(UiError::Stale)
}

fn build(
    world: &mut World,
    parent: Entity,
    id: UiId,
    props: &SidebarProps,
) -> Result<Entity, UiError> {
    let root = root(
        world,
        parent,
        id,
        Family::Sidebar,
        Layout {
            width: Size::Px(props.width),
            height: Size::Fill,
            padding: Space::X16.points(),
            gap: Space::X12.points(),
            ..Layout::column()
        },
    );
    world.insert(root, Radius(28.0)); // design-lint: Sheet-scale glass corner; the Corner scale stops at overlays.
    world.insert(root, CornerSmoothing::CONTINUOUS);
    let title = crate::text(world, root, &props.title, Typography::Heading)?;
    world.insert(title, Owned(root));
    let body = world.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    own(world, root, body, root);
    let layer = |world: &mut World| {
        let e = world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                gap: Space::X2.points(),
                ..Layout::column()
            },
            Absolute::fill(0.0),
        ));
        own(world, root, e, body);
        e
    };
    let under = layer(world);
    let list = layer(world);
    // One pill for every row, so it can travel between sections.
    let pill = world.spawn((
        box_size(0.0, 0.0),
        absolute(0.0, 0.0),
        CornerSmoothing::CONTINUOUS,
        SurfaceAppearance::glass(
            Material::glass().thickness(4.0).bevel(10.0).roughness(0.2),
            Token::Selected,
        ),
        motion::LayoutMotion(motion::Spring::SNAPPY.into()),
    ));
    world.insert(pill, Hidden);
    own(world, root, pill, under);
    world.insert(
        root,
        SidebarState {
            props: SidebarProps {
                // Empty structure, so the first mount builds the rows.
                sections: Vec::new(),
                footer: Vec::new(),
                ..props.clone()
            },
            title,
            body,
            under,
            list,
            pill,
            built: Vec::new(),
            rows: Vec::new(),
        },
    );
    Ok(root)
}

/// Replace the section and footer containers with ones for `props`.
fn rebuild(world: &mut World, root: Entity, props: &SidebarProps) -> Result<(), UiError> {
    let state = world
        .get::<SidebarState>(root)
        .ok_or(UiError::Stale)?
        .clone();
    for container in state.built {
        let mut owned = vec![container];
        let mut i = 0;
        while i < owned.len() {
            owned.extend(children_of(world, owned[i]));
            i += 1;
        }
        forget_interaction_targets(world, &owned);
        despawn(world, container);
    }
    let mut built = Vec::new();
    let mut rows = Vec::new();
    let column = |world: &mut World, gap: f32| {
        let e = world.spawn((Layout {
            width: Size::Fill,
            gap,
            ..Layout::column()
        },));
        own(world, root, e, state.list);
        e
    };
    for section in &props.sections {
        let container = column(world, Space::X2.points());
        built.push(container);
        if let Some(title) = &section.title {
            let heading = crate::text(world, container, title, Typography::Caption)?;
            world.insert(heading, Owned(root));
            world.insert(heading, AccessMark(AccessRole::Heading));
        }
        for item in &section.items {
            rows.push((
                item.id,
                container,
                mount_row(world, container, item, false)?,
            ));
        }
    }
    let spacer = world.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    own(world, root, spacer, state.list);
    built.push(spacer);
    let footer = column(world, Space::X2.points());
    built.push(footer);
    for item in &props.footer {
        rows.push((item.id, footer, mount_row(world, footer, item, false)?));
    }
    let s = world.get_mut::<SidebarState>(root).unwrap();
    s.built = built;
    s.rows = rows;
    Ok(())
}

fn mount_row(
    world: &mut World,
    container: Entity,
    item: &SidebarItem,
    selected: bool,
) -> Result<ControlHandle, UiError> {
    let props = ButtonProps::new(&item.label, item.intent);
    let row = crate::controls::NavigationRow::mount(
        world,
        container,
        item.id,
        props,
        NavigationMeta {
            selected,
            ..Default::default()
        },
    )?;
    if let Some(layout) = world.get_mut::<Layout>(row.root) {
        layout.width = Size::Fill;
    }
    match item.icon {
        Some(icon) => world.insert(row.root, crate::controls::LeadingIcon(icon)),
        None => {
            world.remove::<crate::controls::LeadingIcon>(row.root);
        }
    }
    Ok(row)
}

/// Push labels, intents and selection into the rows.
fn apply_rows(world: &mut World, root: Entity) -> Result<(), UiError> {
    let state = world
        .get::<SidebarState>(root)
        .ok_or(UiError::Stale)?
        .clone();
    let items: Vec<SidebarItem> = state.props.items().cloned().collect();
    for (id, container, _) in &state.rows {
        let item = items.iter().find(|i| i.id == *id).ok_or(UiError::Stale)?;
        mount_row(world, *container, item, state.props.selected == Some(*id))?;
    }
    Ok(())
}

/// Per frame, before controls resolve: switch rows between glass and solid
/// treatment, and move the pill onto the selected row.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    for root in world.entities_with::<SidebarState>() {
        let Ok(state) = (SidebarHandle { root }).state(world) else {
            continue;
        };
        let glass = crate::style::glass_active(world, root, &theme);
        for (_, _, row) in &state.rows {
            if glass {
                world.insert(row.root, GlassRow);
            } else {
                world.remove::<GlassRow>(row.root);
            }
        }
        let target = state
            .props
            .selected
            .and_then(|id| state.rows.iter().find(|(r, ..)| *r == id))
            .and_then(|(_, _, row)| world.get::<Rect>(row.root).copied())
            .zip(world.get::<Rect>(state.under).copied())
            .filter(|(row, _)| row.w > 0.0 && row.h > 0.0);
        match target.filter(|_| glass) {
            Some((row, body)) => {
                world.insert(state.pill, absolute(row.x - body.x, row.y - body.y));
                world.insert(state.pill, box_size(row.w, row.h));
                world.insert(state.pill, Radius(row.h * 0.5));
                world.remove::<Hidden>(state.pill);
            }
            None => world.insert(state.pill, Hidden),
        }
    }
}
