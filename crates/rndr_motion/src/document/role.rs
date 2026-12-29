//! What an object is in a game.

use super::*;

/// What an [`Object`] is when its scene is played. What is attached to it is the
/// same, unless that has a role of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// In the way, and to stand on.
    #[default]
    Solid,
    /// Only to look at. The player goes through it.
    Scenery,
    /// Solid, and falls and gets pushed around.
    Loose,
    /// To collect.
    Coin,
    /// Hurts.
    Danger,
    /// Where the game is won.
    Goal,
    /// Where to go on from after getting hurt.
    Checkpoint,
    /// Solid until it is opened.
    Door,
    /// A character that goes after the player.
    Enemy,
    /// Someone to play as. Several play together.
    Hero,
}

impl Role {
    /// Every role.
    pub const ALL: [Self; 10] = [
        Self::Solid,
        Self::Scenery,
        Self::Loose,
        Self::Coin,
        Self::Danger,
        Self::Goal,
        Self::Checkpoint,
        Self::Door,
        Self::Enemy,
        Self::Hero,
    ];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Scenery => "Scenery",
            Self::Loose => "Loose",
            Self::Coin => "Coin",
            Self::Danger => "Danger",
            Self::Goal => "Goal",
            Self::Checkpoint => "Checkpoint",
            Self::Door => "Door",
            Self::Enemy => "Enemy",
            Self::Hero => "Hero",
        }
    }

    /// Whether it is in the way.
    pub fn is_solid(self) -> bool {
        matches!(self, Self::Solid | Self::Loose | Self::Door | Self::Hero)
    }
}

pub(super) fn is_plain(role: &Role) -> bool {
    *role == Role::default()
}

impl Document {
    /// What an object is in a game: its own role, or else that of what it is
    /// attached to.
    pub fn role(&self, id: ObjectId) -> Role {
        let mut roles = self.chain(Some(id)).map(|object| object.role);
        roles.find(|role| !is_plain(role)).unwrap_or_default()
    }

    /// All objects by their id, for whoever asks for many of them.
    pub(super) fn by_id(&self) -> HashMap<ObjectId, &Object> {
        self.objects
            .iter()
            .map(|object| (object.id, object))
            .collect()
    }
}

/// The same as [`Document::role`], with all objects [`by id`](Document::by_id).
pub(super) fn role_in(all: &HashMap<ObjectId, &Object>, id: ObjectId) -> Role {
    let mut next = all.get(&id);
    while let Some(object) = next {
        if !is_plain(&object.role) {
            return object.role;
        }
        next = object.parent.and_then(|on| all.get(&on));
    }
    Role::default()
}
