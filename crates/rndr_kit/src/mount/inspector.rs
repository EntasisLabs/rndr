//! An inspector over `rndr_ui`'s, with ids kept by path.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use rndr_core::{children_of, Component, Entity, World};
use rndr_ui::data::{
    Choice, GroupId, InspectorProps, ObjectId, Property, PropertyGroup, PropertyId,
    PropertyInspector, PropertyKind, PropertyValue,
};
use rndr_ui::{UiError, UiId};

use super::{Problem, Route, Send, Tree};
use crate::element::{Element, Inspector, Prop, PropKind};
use crate::tree::{Content, Slot};

/// The ids given to the groups and properties at each path, so a property
/// keeps its draft and place while the view changes around it.
#[derive(Clone, Default)]
struct Ids {
    groups: HashMap<String, u64>,
    props: HashMap<String, u64>,
    next: u64,
}
impl Component for Ids {}
impl Ids {
    fn of(map: &mut HashMap<String, u64>, next: &mut u64, path: &str) -> u64 {
        *map.entry(path.to_string()).or_insert_with(|| {
            *next += 1;
            *next
        })
    }
}

/// What a route sends for each property.
pub(crate) type Commits<A> = HashMap<u64, Send<PropertyValue, Option<A>>>;

impl<A: Clone + 'static> Tree<A> {
    pub(super) fn inspector(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        id: UiId,
        ins: Inspector<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let at = |name: &str| match path {
            "" => name.to_string(),
            path => format!("{path}/{name}"),
        };
        // Each property with its group's path, its own path and its group's label.
        let mut found: Vec<(String, String, String, Prop<A>)> = Vec::new();
        let loose = (path.to_string(), ins.label.clone());
        let mut take =
            |group: &(String, String), name: String, view: crate::tree::View<A>| match view.element
            {
                Element::Property(prop) => {
                    found.push((group.0.clone(), name, group.1.clone(), prop));
                    Ok(())
                }
                _ => Err(UiError::InvalidProps),
            };
        for slot in ins.slots {
            for (name, view) in rows_of(slot, &at) {
                match view.element {
                    Element::Group(group) => {
                        let head = (name.clone(), group.label);
                        let at = |n: &str| format!("{name}/{n}");
                        for slot in group.slots {
                            for (name, view) in rows_of(slot, &at) {
                                take(&head, name, view)?;
                            }
                        }
                    }
                    _ => take(&loose, name, view)?,
                }
            }
        }

        let mut ids = old
            .and_then(|root| world.get::<Ids>(root).cloned())
            .unwrap_or_default();
        let mut groups: Vec<PropertyGroup> = Vec::new();
        let mut fields = Vec::new();
        let mut commits: Commits<A> = HashMap::new();
        let mut named = Vec::new();
        let mut group_paths = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (group_path, prop_path, group_label, prop) in found {
            if !seen.insert(prop_path.clone()) {
                self.problems.push(Problem {
                    path: prop_path,
                    error: UiError::IdentityConflict,
                });
                continue;
            }
            let group = GroupId(Ids::of(&mut ids.groups, &mut ids.next, &group_path));
            group_paths.push(group_path);
            if !groups.iter().any(|g| g.id == group) {
                groups.push(PropertyGroup {
                    id: group,
                    label: group_label,
                });
            }
            let pid = PropertyId(Ids::of(&mut ids.props, &mut ids.next, &prop_path));
            let kind = match prop.kind {
                PropKind::Text { max } => PropertyKind::Text { max_chars: max },
                PropKind::Number { min, max } => PropertyKind::Number { min, max },
                PropKind::Bool => PropertyKind::Boolean,
                PropKind::Choice(labels) => PropertyKind::Choice(
                    labels
                        .into_iter()
                        .enumerate()
                        .map(|(i, label)| Choice {
                            id: i as u64 + 1,
                            label,
                        })
                        .collect(),
                ),
            };
            // A choice the view gave none of shows the first.
            let value = match prop.value {
                PropertyValue::Choice(0) => PropertyValue::Choice(1),
                value => value,
            };
            if let Some(send) = prop.on_commit.filter(|_| prop.enabled && !prop.readonly) {
                commits.insert(pid.0, send);
            }
            named.push((prop_path, pid));
            fields.push(Property {
                id: pid,
                group,
                label: prop.label,
                description: prop.description,
                kind,
                value,
                enabled: prop.enabled,
                readonly: prop.readonly,
                validation: prop.error,
                validate: None,
            });
        }

        let object = ins.object.map_or(1, |key| {
            let mut hash = DefaultHasher::new();
            key.hash(&mut hash);
            hash.finish() | 1
        });
        let mut props = InspectorProps::new(ins.label, ObjectId(object));
        props.empty = ins.empty;
        let handle =
            PropertyInspector::mount(world, parent, id, props, &groups, &fields, |_, _, _| {})?;
        // Ids no longer used are forgotten, so a path that comes back is new.
        ids.props.retain(|p, _| named.iter().any(|(n, _)| n == p));
        ids.groups.retain(|g, _| group_paths.contains(g));
        world.insert(handle.root, ids);

        // Each property's path names its editor's field, or the editor.
        for (prop_path, pid) in named {
            let Some(slot) = handle.slot(world, pid) else {
                continue;
            };
            let field = first_field(world, slot.editor).unwrap_or(slot.editor);
            self.paths.insert(prop_path.clone(), field);
            self.paths
                .insert(format!("{prop_path}/commit"), slot.commit);
            self.paths
                .insert(format!("{prop_path}/cancel"), slot.cancel);
        }
        self.routes.insert(handle.root, Route::Inspector(commits));
        Ok(handle.root)
    }
}

/// The views in a slot, each with its path.
fn rows_of<A>(slot: Slot<A>, at: &dyn Fn(&str) -> String) -> Vec<(String, crate::tree::View<A>)> {
    match slot.content {
        Content::One(view) => vec![(at(slot.name), *view)],
        Content::Rows(rows) => rows
            .list
            .into_iter()
            .map(|(key, view)| (format!("{}/{key}", at(slot.name)), view))
            .collect(),
    }
}

/// The text field in an editor, which takes typing.
fn first_field(world: &World, editor: Entity) -> Option<Entity> {
    let mut stack = vec![editor];
    while let Some(e) = stack.pop() {
        if world.has::<rndr_core::TextField>(e) {
            return Some(e);
        }
        stack.extend(children_of(world, e));
    }
    None
}
