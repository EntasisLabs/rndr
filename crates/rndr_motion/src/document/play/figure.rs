//! Someone or something taken out of a scene, to walk around by itself.

use super::*;

/// What walks around: a character, or an object with all that is on it.
pub struct Figure {
    /// What all the rest of it is attached to.
    pub id: ObjectId,
    pub own: HashSet<ObjectId>,
    /// Animations, and how it is posed without them.
    pub cast: Option<Cast>,
    /// The arms and legs of who is made of shapes.
    pub limbs: Option<Limbs>,
    /// Where `id` is, from the feet, and its turn, when it faces +Z.
    pub root: Place,
    pub tall: f32,
    /// Half its width.
    pub wide: f32,
    pub feet: Vec3,
    /// Radians about the Y axis. Zero is toward +Z.
    pub facing: f32,
}

impl Figure {
    /// Take `id` off what it is on in `stage`, where it is on `frame`. When it is
    /// the first bone of a character, that is `character`.
    pub fn free(
        stage: &mut Document,
        id: ObjectId,
        character: Option<&Character>,
        frame: f32,
    ) -> Option<Self> {
        // It walks off with everything on it, and away from what it is on.
        let own = stage.group(id);
        let still = frame.round() as u32;
        let planted = stage.objects.iter().filter(|o| o.is_planted());
        let planted: Vec<ObjectId> = planted.map(|o| o.id).collect();
        for id in planted.into_iter().filter(|id| own.contains(id)) {
            stage.let_go(id, still).ok()?;
        }
        let place = stage.places(frame)[&id];
        let facing = heading(place.turn);
        let root = stage.find(id).ok()?;
        root.parent = None;
        root.position = Track::new(place.at);
        root.rotation = Track::new(degrees_near(place.turn, Vec3::ZERO));

        let (feet, tall, wide, cast, limbs);
        if let Some(character) = character {
            let joint = stage.joints(character).ok()?[0];
            tall = character.model.size().y.max(0.1);
            wide = tall * 0.16;
            let on = place.at - facing * joint.with_y(0.0);
            feet = on.with_y(stage.floor(character, still).max(0.0));
            cast = Some(Cast::new(stage, character.clone(), still, feet, facing));
            limbs = None;
        } else {
            let mut low = Vec3::INFINITY;
            let mut high = Vec3::NEG_INFINITY;
            let places = stage.places(frame);
            for object in stage.objects.iter().filter(|o| own.contains(&o.id)) {
                let solid = Solid::new(object.id, &stage.place(object, frame, &places).cube);
                let half = solid.reach();
                low = low.min(solid.at - half);
                high = high.max(solid.at + half);
            }
            let size = (high - low).max(Vec3::splat(0.1));
            tall = size.y;
            wide = (size.x.min(size.z) * 0.5).clamp(tall * 0.1, tall * 0.5);
            feet = ((low + high) * 0.5).with_y(low.y.max(0.0));
            cast = None;
            let paces = [WALK * tall, RUN * tall];
            limbs = Limbs::new(stage, &own, id, still, paces);
        }
        let back = facing.inverse();
        let front = cast.as_ref().map_or(0.0, Cast::front);
        Some(Self {
            id,
            own,
            root: Place {
                at: back * (place.at - feet),
                turn: back * place.turn,
            },
            tall,
            wide,
            feet,
            facing: about(facing) + front,
            cast,
            limbs,
        })
    }
}

/// The radians of a turn about the Y axis.
pub fn about(turn: Quat) -> f32 {
    let (sin, cos) = (2.0 * turn.w * turn.y, 1.0 - 2.0 * turn.y * turn.y);
    sin.atan2(cos)
}
