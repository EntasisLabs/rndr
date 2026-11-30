//! Accordion: titled sections whose bodies expand and collapse. Each body is
//! a slot for caller content, which stays mounted while closed, so its state
//! survives. Open state belongs to the accordion, like a switch's value: a
//! header click toggles it and reports [`AccordionToggled`]; programmatic
//! changes are silent.
use super::*;

/// Stacked expandable sections.
pub struct Accordion;

/// One section of an [`Accordion`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccordionSection {
    /// Stable identity, unique within the accordion.
    pub id: UiId,
    /// Header text and the disclosure's accessible name.
    pub title: String,
}
impl AccordionSection {
    /// A section.
    pub fn new(id: UiId, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
        }
    }
}

/// The user opened or closed a section. Programmatic changes are silent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccordionToggled {
    /// The accordion root.
    pub accordion: Entity,
    /// The section toggled.
    pub section: UiId,
    /// Whether it is now open.
    pub open: bool,
}
impl Event for AccordionToggled {}

/// Retained accordion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccordionHandle {
    /// Stable layout root.
    pub root: Entity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    id: UiId,
    open: bool,
    wrapper: Entity,
    header: Entity,
    title: Entity,
    chevron: Entity,
    /// Clips the body and glides its height.
    panel: Entity,
    /// Caller content slot.
    body: Entity,
}

#[derive(Clone)]
struct AccordionState {
    single: bool,
    parts: Vec<Part>,
}
impl Component for AccordionState {}

/// On each header: the accordion and section it toggles.
#[derive(Clone, Copy)]
struct HeaderOf {
    accordion: Entity,
    id: UiId,
}
impl Component for HeaderOf {}

impl Accordion {
    /// Mount or reconcile by key. `open` lists sections that start open; it
    /// applies only to sections created by this call, so existing sections
    /// keep their state. With `single`, opening a section closes the others.
    /// Changing which sections exist, or their order, rebuilds them and
    /// detaches their bodies' content.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        sections: &[AccordionSection],
        open: &[UiId],
        single: bool,
    ) -> Result<AccordionHandle, UiError> {
        let mut seen = Vec::new();
        let valid = !sections.is_empty()
            && sections.iter().all(|s| {
                let fresh = !seen.contains(&s.id);
                seen.push(s.id);
                fresh && !s.title.trim().is_empty()
            });
        if !valid {
            return Err(UiError::InvalidProps);
        }
        let root = match existing(world, parent, id, Family::Accordion)? {
            Some(root) => root,
            None => {
                let root = root(
                    world,
                    parent,
                    id,
                    Family::Accordion,
                    Layout {
                        width: Size::Fill,
                        ..Layout::column()
                    },
                );
                world.insert(
                    root,
                    AccordionState {
                        single,
                        parts: Vec::new(),
                    },
                );
                root
            }
        };
        let handle = AccordionHandle { root };
        let mut state = handle.state(world)?;
        let same = state.parts.len() == sections.len()
            && state.parts.iter().zip(sections).all(|(p, s)| p.id == s.id);
        if !same {
            let old = std::mem::take(&mut state.parts);
            for p in &old {
                destroy_part(world, root, p);
            }
            for (i, section) in sections.iter().enumerate() {
                let was = old.iter().find(|p| p.id == section.id).map(|p| p.open);
                let start = was.unwrap_or_else(|| open.contains(&section.id));
                state
                    .parts
                    .push(build_part(world, root, section, start, i > 0)?);
            }
        }
        for (p, section) in state.parts.iter().zip(sections) {
            world.get_mut::<Label>(p.title).unwrap().text = section.title.clone();
            name(world, p.header, &section.title);
        }
        state.single = single;
        if single {
            // Keep at most the first open section.
            let mut kept = false;
            for p in &mut state.parts {
                if p.open && kept {
                    p.open = false;
                }
                kept |= p.open;
            }
        }
        world.insert(root, state);
        Ok(handle)
    }
}

impl AccordionHandle {
    fn state(self, world: &World) -> Result<AccordionState, UiError> {
        let s = world
            .get::<AccordionState>(self.root)
            .ok_or(UiError::Stale)?;
        let valid = world.has::<Layout>(self.root)
            && s.parts.iter().all(|p| {
                slot(world, self.root, p.wrapper, self.root)
                    && slot(world, self.root, p.header, p.wrapper)
                    && slot(world, self.root, p.panel, p.wrapper)
                    && slot(world, self.root, p.body, p.panel)
            });
        valid.then(|| s.clone()).ok_or(UiError::Stale)
    }
    fn part(self, world: &World, section: UiId) -> Result<Part, UiError> {
        self.state(world)?
            .parts
            .into_iter()
            .find(|p| p.id == section)
            .ok_or(UiError::InvalidProps)
    }
    /// The section's body: mount its content here. Children are borrowed.
    pub fn content(self, world: &World, section: UiId) -> Result<Entity, UiError> {
        Ok(self.part(world, section)?.body)
    }
    /// The section's header button.
    pub fn header(self, world: &World, section: UiId) -> Result<Entity, UiError> {
        Ok(self.part(world, section)?.header)
    }
    /// Whether a section is open.
    pub fn is_open(self, world: &World, section: UiId) -> Result<bool, UiError> {
        Ok(self.part(world, section)?.open)
    }
    /// Open or close a section silently. In single mode opening closes the rest.
    pub fn set_open(self, world: &mut World, section: UiId, open: bool) -> Result<(), UiError> {
        self.part(world, section)?;
        set_open(world, self.root, section, open);
        Ok(())
    }
    /// Remove the accordion; content in the bodies is detached, not destroyed.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

fn build_part(
    world: &mut World,
    root: Entity,
    section: &AccordionSection,
    open: bool,
    rule: bool,
) -> Result<Part, UiError> {
    let wrapper = world.spawn((Layout {
        width: Size::Fill,
        ..Layout::column()
    },));
    own(world, root, wrapper, root);
    if rule {
        // A hairline between sections, drawn as the wrapper's top edge.
        world.insert(wrapper, AccordionRule);
    }
    let header = world.spawn((Layout {
        width: Size::Fill,
        padding: Space::X8.points(),
        gap: Space::X8.points(),
        min_height: 40.0,
        ..Layout::row()
    },));
    own(world, root, header, wrapper);
    world.insert(header, Align::center());
    world.insert(header, Radius(Corner::FocusGap.points()));
    button(world, header, "rndr-ui:accordion", toggle);
    world.insert(header, Focusable);
    world.insert(
        header,
        HeaderOf {
            accordion: root,
            id: section.id,
        },
    );
    let title = crate::text(world, header, &section.title, Typography::Emphasis)?;
    world.insert(title, Owned(root));
    // Hugs its glyph, so rotation pivots on the glyph's centre.
    let chevron = world.spawn((
        Layout {
            width: Size::Hug,
            height: Size::Hug,
            ..Layout::column()
        },
        Label::new(Icon::ChevronDown.scalar().to_string()),
        LabelBox::CONTENT,
    ));
    own(world, root, chevron, header);
    let panel = world.spawn((Layout {
        width: Size::Fill,
        height: if open { Size::Hug } else { Size::Px(0.0) },
        ..Layout::column()
    },));
    own(world, root, panel, wrapper);
    let body = world.spawn((Layout {
        width: Size::Fill,
        padding: Space::X8.points(),
        gap: Space::X8.points(),
        ..Layout::column()
    },));
    own(world, root, body, panel);
    if !open {
        world.insert(body, Hidden);
        world.insert(body, ControlDisabled);
    }
    motion::set(
        world,
        chevron,
        motion::Prop::Rotate,
        if open { std::f32::consts::PI } else { 0.0 },
    );
    Ok(Part {
        id: section.id,
        open,
        wrapper,
        header,
        title,
        chevron,
        panel,
        body,
    })
}

/// Marks a section wrapper drawn with a top hairline.
#[derive(Clone, Copy)]
struct AccordionRule;
impl Component for AccordionRule {}

fn destroy_part(world: &mut World, root: Entity, p: &Part) {
    // Detach caller content before the owned chrome goes.
    for child in children_of(world, p.body) {
        if world.get::<Owned>(child) != Some(&Owned(root)) {
            world.remove::<Parent>(child);
            if let Some(c) = world.get_mut::<Children>(p.body) {
                c.list.retain(|e| *e != child);
            }
        }
    }
    let mut owned = vec![p.wrapper];
    let mut i = 0;
    while i < owned.len() {
        owned.extend(children_of(world, owned[i]));
        i += 1;
    }
    forget_interaction_targets(world, &owned);
    despawn(world, p.wrapper);
}

fn set_open(world: &mut World, root: Entity, section: UiId, open: bool) {
    let Some(s) = world.get_mut::<AccordionState>(root) else {
        return;
    };
    let single = s.single;
    for p in &mut s.parts {
        if p.id == section {
            p.open = open;
        } else if single && open {
            p.open = false;
        }
    }
}

fn toggle(world: &mut World, header: Entity) {
    let Some(h) = world.get::<HeaderOf>(header).copied() else {
        return;
    };
    let Ok(part) = (AccordionHandle { root: h.accordion }).part(world, h.id) else {
        return;
    };
    set_open(world, h.accordion, h.id, !part.open);
    send(
        world,
        AccordionToggled {
            accordion: h.accordion,
            section: h.id,
            open: !part.open,
        },
    );
}

/// Per frame: panel heights and glide, chevrons, hiding fully closed bodies,
/// accessibility, and theme colours.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let ink = theme.color(Token::Text);
    let hover = world.resource::<Input>().and_then(|input| {
        let [x, y] = input.pointer.position;
        hit_test(world, x, y)
    });
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    let visible = crate::style::focus_visible(world);
    let seconds = crate::style::interaction_duration(world).map(|d| d.as_secs_f32());
    for root in world.entities_with::<AccordionState>() {
        let Ok(s) = (AccordionHandle { root }).state(world) else {
            continue;
        };
        for p in &s.parts {
            // Height: hug when open, zero when closed; glide between them.
            match seconds {
                Some(t) => world.insert(
                    p.panel,
                    motion::LayoutMotion(motion::Anim::new(motion::Curve::tween(
                        t.max(0.22),
                        motion::Easing::EaseInOut,
                    ))),
                ),
                None => {
                    world.remove::<motion::LayoutMotion>(p.panel);
                }
            }
            if let Some(layout) = world.get_mut::<Layout>(p.panel) {
                layout.height = if p.open { Size::Hug } else { Size::Px(0.0) };
            }
            if p.open {
                world.remove::<Hidden>(p.body);
                world.remove::<ControlDisabled>(p.body);
            } else {
                // Still drawn while it collapses, but out of reach; hidden
                // from focus and assistive tech once fully closed.
                world.insert(p.body, ControlDisabled);
                let collapsed = world.get::<Rect>(p.panel).is_none_or(|r| r.h <= 0.5);
                if collapsed && !motion::is_animating(world, p.panel) {
                    world.insert(p.body, Hidden);
                }
            }
            let turn = if p.open { std::f32::consts::PI } else { 0.0 };
            if motion::target(world, p.chevron, motion::Prop::Rotate) != Some(turn) {
                match seconds {
                    Some(t) => motion::animate(
                        world,
                        p.chevron,
                        motion::Prop::Rotate,
                        turn,
                        motion::Curve::tween(t.max(0.22), motion::Easing::EaseInOut),
                    ),
                    None => motion::set(world, p.chevron, motion::Prop::Rotate, turn),
                }
            }
            world.insert(
                p.header,
                SelectionAccess {
                    role: AccessRole::Disclosure,
                    checked: None,
                    expanded: Some(p.open),
                    multiselect: false,
                    controls: Some(p.body),
                    labelled_by: None,
                    active_descendant: None,
                },
            );
            let hovered = hover.is_some_and(|e| {
                e == p.header || world.get::<Parent>(e).map(|x| x.entity) == Some(p.header)
            });
            world.insert(
                p.header,
                if hovered {
                    ink.with_alpha(0.06)
                } else {
                    Color::TRANSPARENT
                },
            );
            if focus == Some(p.header) && visible {
                world.insert(p.header, crate::style::keyboard_focus_ring(&theme));
            } else {
                world.remove::<Border>(p.header);
            }
            world.insert(
                p.chevron,
                UiRecipe(UiStyle {
                    foreground: Some(Token::Secondary.into()),
                    typography: Some(Typography::Label),
                    ..UiStyle::default()
                }),
            );
            if world.has::<AccordionRule>(p.wrapper) {
                world.insert(
                    p.wrapper,
                    BorderSides {
                        color: ink.with_alpha(0.12),
                        widths: [1.0, 0.0, 0.0, 0.0],
                        dash: None,
                    },
                );
            }
        }
    }
}
