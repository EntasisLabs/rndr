//! Avatars and conversations over `rndr_ui`'s.

use std::hash::{DefaultHasher, Hash, Hasher};

use rndr_core::{Entity, World};
use rndr_ui::{
    Avatar as UiAvatar, AvatarGroup, AvatarProps, Conversation as UiConversation,
    ConversationMessage, ConversationProps, UiError, UiId,
};

use super::{load_image, Problem, Tree};
use crate::element::{Avatar, Avatars, Conversation, Element, Message};
use crate::tree::{Content, Key, Slot};

/// A message's id in the conversation: its key, hashed.
fn message_id(key: &Key) -> u64 {
    let mut hash = DefaultHasher::new();
    key.hash(&mut hash);
    hash.finish()
}

fn avatar_props(world: &mut World, avatar: Avatar) -> AvatarProps {
    let mut props = AvatarProps::new(avatar.name).size(avatar.size);
    if let Some(image) = avatar.image {
        load_image(world, &image);
        props = props.image(image.id);
    }
    if let Some(status) = avatar.status {
        props = props.status(status);
    }
    props
}

impl<A: Clone + 'static> Tree<A> {
    pub(super) fn avatar(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        avatar: Avatar,
    ) -> Result<Entity, UiError> {
        let props = avatar_props(world, avatar);
        Ok(UiAvatar::mount(world, parent, id, props)?.root)
    }

    pub(super) fn avatars(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        group: Avatars<A>,
    ) -> Result<Entity, UiError> {
        let mut people = Vec::new();
        for (_, element) in children(group.slots, "") {
            let Element::Avatar(avatar) = element else {
                return Err(UiError::InvalidProps);
            };
            people.push(avatar_props(world, avatar));
        }
        Ok(AvatarGroup::mount(world, parent, id, &people, group.max, group.size)?.root)
    }

    pub(super) fn conversation(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        conv: Conversation<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let mut messages = Vec::new();
        let mut paths = Vec::new();
        for (at, element) in children(conv.slots, path) {
            let Element::Message(m) = element else {
                return Err(UiError::InvalidProps);
            };
            let id = message_id(&Key::Text(at.as_str().into()));
            if messages
                .iter()
                .any(|known: &ConversationMessage| known.id == id)
            {
                self.problems.push(Problem {
                    path: at,
                    error: UiError::IdentityConflict,
                });
                continue;
            }
            paths.push((at, id));
            messages.push(lower(id, m));
        }
        let mut props = ConversationProps::new(conv.label);
        props.names = conv.names;
        props.max_width = conv.max_width;
        let handle = UiConversation::mount(world, parent, id, props, &messages)?;
        // Each message's path names its bubble.
        for (at, id) in paths {
            if let Ok(Some(bubble)) = handle.bubble(world, id) {
                self.paths.insert(at, bubble);
            }
        }
        Ok(handle.root)
    }
}

fn lower(id: u64, m: Message) -> ConversationMessage {
    ConversationMessage {
        id,
        own: m.own,
        sender: m.sender,
        text: m.text,
        at: m.at,
        day: m.day,
        time: m.time,
    }
}

/// The elements in `slots`, each with its path under `path`: a named one
/// by its name, a row by its slot and key.
fn children<A>(slots: Vec<Slot<A>>, path: &str) -> Vec<(String, Element<A>)> {
    let at = |name: &str| match path {
        "" => name.to_string(),
        path => format!("{path}/{name}"),
    };
    let mut out = Vec::new();
    for slot in slots {
        match slot.content {
            Content::One(view) => out.push((at(slot.name), view.element)),
            Content::Rows(rows) => {
                for (key, view) in rows.list {
                    out.push((format!("{}/{key}", at(slot.name)), view.element));
                }
            }
        }
    }
    out
}
