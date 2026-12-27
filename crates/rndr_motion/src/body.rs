//! Which bones of a skeleton are which parts of a person, whatever they are called.
//!
//! Names come first, and how the bones hang together settles what they leave open.
//! Left and right only ever come from names.

use std::collections::HashMap;

use glam::Vec3;

/// What a name can say a bone is. Some words are used for more than one part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Word {
    Hips,
    Spine,
    Neck,
    Head,
    Collar,
    /// The collar bone, or the upper arm of one that has another word for that.
    Shoulder,
    UpperArm,
    /// The upper arm, or the lower one after it.
    Arm,
    LowerArm,
    Hand,
    /// Beside the hips, and the upper leg if nothing else is.
    Hip,
    UpperLeg,
    /// The upper leg, or the lower one after it.
    Leg,
    LowerLeg,
    Ankle,
    /// Where the ankle is, or the toes of one that has another word for that.
    Foot,
    Toes,
    /// Counted from the thumb.
    Finger(usize),
}

/// The words of Mixamo, Unity and VRM, Unreal, Blender and Rigify, 3ds Max, Maya,
/// Daz and Poser, and of recorded movements, without spaces.
#[rustfmt::skip]
const WORDS: &[(Word, &[&str])] = &[
    (Word::Hips, &["hips", "hip", "pelvis"]),
    (Word::Spine, &[
        "spine", "chest", "upperchest", "torso", "abdomen", "waist", "lowerback", "upperback",
        "thorax", "ribcage",
    ]),
    (Word::Neck, &["neck", "lowerneck", "upperneck", "necktwist"]),
    (Word::Head, &["head"]),
    (Word::Collar, &["clavicle", "collar", "collarbone", "scapula"]),
    (Word::Shoulder, &["shoulder", "shldr"]),
    (Word::UpperArm, &["upperarm", "uparm", "armupper", "humerus", "bicep"]),
    (Word::Arm, &["arm"]),
    (Word::LowerArm, &["forearm", "lowerarm", "lowarm", "armlower", "elbow", "radius"]),
    (Word::Hand, &["hand", "wrist"]),
    (Word::Hip, &["hipjoint"]),
    (Word::UpperLeg, &["upleg", "upperleg", "legupper", "thigh", "femur"]),
    (Word::Leg, &["leg"]),
    (Word::LowerLeg, &["lowerleg", "lowleg", "leglower", "shin", "calf", "knee", "tibia"]),
    (Word::Ankle, &["ankle"]),
    (Word::Foot, &["foot"]),
    (Word::Toes, &["toe", "toes", "toebase", "ball"]),
    (Word::Finger(0), &["thumb", "thumbmetacarpal"]),
    (Word::Finger(1), &["index", "indexfinger", "pointer"]),
    (Word::Finger(2), &["middle", "middlefinger", "mid"]),
    (Word::Finger(3), &["ring", "ringfinger"]),
    (Word::Finger(4), &["pinky", "little", "littlefinger"]),
];

const LEFT: &[&str] = &["left", "l", "lft"];
const RIGHT: &[&str] = &["right", "r", "rgt"];

/// Words that say nothing about which part it is.
#[rustfmt::skip]
const PLAIN: &[&str] = &[
    "bone", "joint", "jnt", "bind", "m", "c", "proximal", "intermediate", "distal",
];

/// Words for bones that help others move, and that aren't parts themselves.
#[rustfmt::skip]
const HELPERS: &[&str] = &[
    "ik", "fk", "pole", "target", "ctrl", "control", "twist", "roll", "aim", "tweak", "mch", "org",
    "adj", "sec", "end", "tip", "nub", "helper", "corrective",
];

/// The bones of a file, in any order.
pub(crate) struct Skeleton<'a> {
    pub names: Vec<&'a str>,
    pub parents: Vec<Option<usize>>,
    /// Where they are at rest. Up is +Y.
    pub joints: Vec<Vec3>,
    /// Whether an animation moves them. Others can be anything with a name.
    pub moved: Vec<bool>,
}

/// The parts of a person.
#[derive(Debug, PartialEq)]
pub(crate) struct Body {
    pub hips: usize,
    /// From the hips up. The last one carries the arms.
    pub spine: Vec<usize>,
    pub neck: Vec<usize>,
    pub head: Option<usize>,
    /// Left and right.
    pub sides: [Side; 2],
    /// Bones that help a part of a limb, and that part.
    pub helpers: Vec<(usize, usize)>,
}

/// An arm and a leg.
#[derive(Debug, PartialEq)]
pub(crate) struct Side {
    pub collar: Option<usize>,
    /// The upper and the lower one.
    pub arm: [usize; 2],
    pub hand: Option<usize>,
    /// From the thumb on, each from the hand out.
    pub fingers: [Vec<usize>; 5],
    /// The upper one, the lower one and the foot.
    pub leg: [usize; 3],
    pub toes: Option<usize>,
}

/// What the name of a bone says.
struct Label {
    word: Option<Word>,
    side: Option<usize>,
    /// What comes before that, such as `J_Bip`.
    start: String,
    helps: bool,
    /// The part it helps, or the same as `word`.
    about: Option<Word>,
}

/// `LeftForeArm`, `forearm_l_01` and `Bip01 L Forearm` as words in small letters.
fn split(name: &str) -> Vec<String> {
    let letters: Vec<char> = name.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut new = true;
    for (i, c) in letters.iter().enumerate() {
        if !c.is_alphanumeric() {
            new = true;
            continue;
        }
        let before = i.checked_sub(1).map(|i| letters[i]);
        let small = letters.get(i + 1).is_some_and(|c| c.is_lowercase());
        // `LHip` is `L` and `Hip`.
        let hump = |b: char| b.is_lowercase() || (b.is_uppercase() && small);
        let hump = c.is_uppercase() && before.is_some_and(hump);
        let number = before.is_some_and(|b| b.is_numeric() != c.is_numeric());
        if new || hump || number {
            words.push(String::new());
        }
        new = false;
        if let Some(word) = words.last_mut() {
            word.extend(c.to_lowercase());
        }
    }
    words
}

fn known(word: &str) -> Option<Word> {
    let mut all = WORDS.iter();
    all.find(|(_, words)| words.contains(&word)).map(|w| w.0)
}

impl Label {
    fn read(name: &str) -> Self {
        let is = |list: &[&str], word: &String| list.contains(&word.as_str());
        let mut words = split(name);
        let mut side = words.iter().find_map(|word| {
            let left = is(LEFT, word).then_some(0);
            left.or(is(RIGHT, word).then_some(1))
        });
        // 3ds Max counts them: `Finger0` is the thumb, and `Finger12` the third part
        // of the one beside it.
        let finger = words.iter().position(|word| word == "finger");
        let finger = finger.and_then(|at| words.get(at + 1)?.chars().next()?.to_digit(10));
        words.retain(|w| {
            let number = w.chars().all(char::is_numeric);
            !number && ![LEFT, RIGHT, PLAIN].iter().any(|list| is(list, w))
        });

        // The end of a name says what it is, and the start what it belongs to.
        let count = words.len();
        let found = (0..count).find_map(|at| Some((at, known(&words[at..].concat())?)));
        let (mut at, mut word) = found.map_or((count, None), |(at, word)| (at, Some(word)));
        if let (Some("finger"), Some(finger @ 0..=4)) = (words.last().map(String::as_str), finger) {
            (at, word) = (count - 1, Some(Word::Finger(finger as usize)));
        }
        // `lfemur`
        if let ([only], None, None) = (&words[..], word, side) {
            for (at, letter) in ["l", "r"].into_iter().enumerate() {
                if let Some(limb) = only.strip_prefix(letter).and_then(known) {
                    (word, side) = (Some(limb), Some(at));
                }
            }
        }
        let about = word;
        let helps = |words: &[String]| words.iter().any(|word| is(HELPERS, word));
        if helps(&words[..at]) {
            word = None;
        }
        // The one of Rigify is beside the leg.
        let pelvis = words.last().is_some_and(|word| word == "pelvis");
        word = match (word, side) {
            (Some(Word::Hips), Some(_)) => (!pelvis).then_some(Word::Hip),
            (word, _) => word,
        };
        Self {
            helps: word.is_none() && helps(&words),
            about,
            word,
            side,
            start: words[..at].concat(),
        }
    }
}

/// A skeleton while its parts are looked for, without the bones that help.
struct Search<'a> {
    bones: &'a Skeleton<'a>,
    labels: Vec<Label>,
    /// The next bone up that isn't left out.
    parents: Vec<Option<usize>>,
    /// Whether it counts.
    kept: Vec<bool>,
    /// How many are above.
    depths: Vec<usize>,
    /// What most names start with.
    start: String,
}

impl<'a> Search<'a> {
    fn new(bones: &'a Skeleton<'a>) -> Self {
        let mut labels: Vec<Label> = bones.names.iter().map(|name| Label::read(name)).collect();
        // Rigify marks those that bend the skin. The others are for whoever poses it.
        let bends = |label: &Label| label.start.contains("def");
        let marked = labels
            .iter()
            .any(|label| bends(label) && label.word == Some(Word::UpperLeg));
        let kept: Vec<bool> = labels
            .iter()
            .map(|label| !label.helps && (!marked || bends(label)))
            .collect();
        let up = |bone: usize| std::iter::successors(bones.parents[bone], |on| bones.parents[*on]);
        let parents: Vec<Option<usize>> = (0..kept.len())
            .map(|bone| up(bone).find(|on| kept[*on]))
            .collect();
        let depths = (0..kept.len()).map(|bone| up(bone).count()).collect();
        // `Knee` on `LeftUpLeg` is a left one.
        let sides: Vec<Option<usize>> = (0..kept.len())
            .map(|bone| {
                labels[bone]
                    .side
                    .or(up(bone).find_map(|on| labels[on].side))
            })
            .collect();
        for (label, side) in labels.iter_mut().zip(sides) {
            label.side = side;
        }
        let mut starts: HashMap<&str, usize> = HashMap::new();
        for label in labels.iter().filter(|label| label.word.is_some()) {
            *starts.entry(&label.start).or_default() += 1;
        }
        let start = starts
            .into_iter()
            .max_by_key(|(start, count)| (*count, *start));
        Self {
            start: start.map_or(String::new(), |(start, _)| start.into()),
            bones,
            labels,
            parents,
            kept,
            depths,
        }
    }

    fn at(&self, bone: usize) -> Vec3 {
        self.bones.joints[bone]
    }

    fn up(&self, bone: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parents[bone], |on| self.parents[*on])
    }

    fn is_above(&self, above: usize, bone: usize) -> bool {
        self.up(bone).any(|on| on == above)
    }

    /// The bones a word is for, the likeliest first.
    fn all(&self, word: Word, side: Option<usize>) -> Vec<usize> {
        let labels = self.labels.iter().zip(&self.kept).enumerate();
        let fits = |label: &Label| label.word == Some(word) && label.side == side;
        let fits = labels.filter(|(_, (label, kept))| **kept && fits(label));
        let mut fits: Vec<usize> = fits.map(|(bone, _)| bone).collect();
        fits.sort_by_key(|bone| {
            let other = self.labels[*bone].start != self.start;
            let name = self.bones.names[*bone];
            (
                !self.bones.moved[*bone],
                other,
                self.depths[*bone],
                name.len(),
                name,
            )
        });
        fits
    }

    fn first(&self, word: Word, side: Option<usize>) -> Option<usize> {
        self.all(word, side).first().copied()
    }

    /// The bones from the one on `above` down to `bone`.
    fn path(&self, above: usize, bone: usize) -> Vec<usize> {
        let mut path = vec![bone];
        path.extend(self.up(bone).take_while(|on| *on != above));
        path.reverse();
        path
    }

    /// The nearest bone that has both on it.
    fn meet(&self, [a, b]: [usize; 2]) -> Option<usize> {
        self.up(a).find(|on| self.is_above(*on, b))
    }

    /// Bones between the two that aren't left out.
    fn between(&self, above: usize, bone: usize) -> Option<usize> {
        let path = self.is_above(above, bone).then(|| self.path(above, bone))?;
        match path[..] {
            [middle, _] => Some(middle),
            _ => None,
        }
    }

    /// The only bone on `bone`, if it has a length.
    fn below(&self, bone: usize) -> Option<usize> {
        let mut on = (0..self.kept.len()).filter(|on| self.kept[*on]);
        let mut on = on.by_ref().filter(|on| self.parents[*on] == Some(bone));
        let only = on.next().filter(|_| on.next().is_none())?;
        (self.at(only) != self.at(bone)).then_some(only)
    }

    /// The parts of a limb in order, with those that have no word for them.
    fn chain(
        &self,
        [upper, lower, end]: [Option<usize>; 3],
    ) -> Option<([usize; 2], Option<usize>)> {
        let upper = upper?;
        // What is neither on the limb nor moves only has the name, as a mesh can.
        let end = end.filter(|end| self.bones.moved[*end] || self.is_above(upper, *end));
        let lower = lower.or_else(|| self.between(upper, end?))?;
        let end = end.or_else(|| self.below(lower));
        let apart = upper != lower && Some(upper) != end && Some(lower) != end;
        let order = !self.is_above(lower, upper)
            && end.is_none_or(|end| !self.is_above(end, lower) && !self.is_above(end, upper));
        (apart && order).then_some(([upper, lower], end))
    }

    fn side(&self, side: usize) -> Option<Side> {
        let side = Some(side);
        let first = |word| self.first(word, side);

        let mut arms = self.all(Word::Arm, side).into_iter().peekable();
        let shoulder = first(Word::Shoulder);
        let (upper, lower, hand) = (
            first(Word::UpperArm),
            first(Word::LowerArm),
            first(Word::Hand),
        );
        let mut collar = first(Word::Collar);
        if collar.or(shoulder).or(upper).or(lower).or(hand).is_none() && arms.len() == 4 {
            collar = arms.next();
        }
        let upper = upper
            .or_else(|| arms.next())
            .or(shoulder.filter(|_| lower.is_some()));
        let lower = lower.or_else(|| arms.next());
        let hand = hand.or_else(|| arms.next());
        let (arm, hand) = self.chain([upper, lower, hand])?;
        let collar = collar.or(shoulder).filter(|bone| {
            // One that comes later is a part of the arm.
            *bone != arm[0] && !self.is_above(arm[0], *bone)
        });

        let mut legs = self.all(Word::Leg, side).into_iter().peekable();
        let hip = first(Word::Hip);
        let (upper, lower) = (first(Word::UpperLeg), first(Word::LowerLeg));
        let several = lower.is_some() || hip.is_none() || legs.len() > 1;
        let upper = upper.or_else(|| legs.next_if(|_| several)).or(hip);
        let lower = lower.or_else(|| legs.next());
        let (ankle, mut feet) = (first(Word::Ankle), self.all(Word::Foot, side).into_iter());
        let foot = ankle.or_else(|| feet.next()).or_else(|| legs.next());
        let toes = first(Word::Toes);
        let toes = toes
            .or(ankle.and_then(|_| feet.next()))
            .or_else(|| legs.next());
        let (leg, foot) = self.chain([upper, lower, foot])?;
        let foot = foot?;

        // Toes can have the names of fingers.
        let near = |bone: &usize| {
            let far = |from: usize| self.at(*bone).distance(self.at(from));
            hand.is_some_and(|hand| *bone != hand && far(hand) < far(foot))
        };
        let fingers = std::array::from_fn(|finger| {
            let mut all = self.all(Word::Finger(finger), side);
            all.retain(near);
            all.sort_by(|a, b| {
                let far = |bone: usize| hand.map_or(0.0, |on| self.at(on).distance(self.at(bone)));
                let depths = self.depths[*a].cmp(&self.depths[*b]);
                depths.then(far(*a).total_cmp(&far(*b)))
            });
            // The rest are where it ends.
            all.truncate(3);
            all
        });
        Some(Side {
            collar,
            arm,
            hand,
            fingers,
            leg: [leg[0], leg[1], foot],
            toes: toes.filter(|toes| *toes != foot && !leg.contains(toes)),
        })
    }

    fn body(&self) -> Option<Body> {
        let sides = [self.side(0)?, self.side(1)?];
        let up = |a: &usize, b: &usize| self.at(*a).y.total_cmp(&self.at(*b).y);
        let mut spines = self.all(Word::Spine, None);
        spines.sort_by(up);

        let legs = [sides[0].leg[0], sides[1].leg[0]];
        let hips = self.first(Word::Hips, None);
        let hips = hips
            .or_else(|| self.meet(legs))
            .or(spines.first().copied())?;

        // The arms are on the last of the spine. When it isn't in one piece, that
        // is the last one below them.
        let arms = sides
            .each_ref()
            .map(|side| side.collar.unwrap_or(side.arm[0]));
        let level = (self.at(arms[0]).y + self.at(arms[1]).y) * 0.5;
        let chest = self.meet(arms);
        let whole = chest.filter(|chest| *chest == hips || self.is_above(hips, *chest));
        let spine = match whole {
            Some(chest) if chest == hips => Vec::new(),
            Some(chest) => self.path(hips, chest),
            None => {
                let below = spines.iter().copied();
                below
                    .filter(|bone| *bone != hips && self.at(*bone).y < level)
                    .collect()
            }
        };
        let chest = spine.last().copied().unwrap_or(hips);

        // Rigify calls the neck and the head spine too.
        let mut above = self.all(Word::Neck, None);
        above.extend(spines.iter().filter(|bone| self.at(**bone).y >= level));
        above.retain(|bone| *bone != hips && !spine.contains(bone));
        above.sort_by(up);
        let named = self.first(Word::Head, None);
        let last = above.last().copied().filter(|_| above.len() > 1);
        let head = named.or(last);
        let neck = match head {
            Some(head) if self.is_above(chest, head) => {
                let mut path = self.path(chest, head);
                path.pop();
                path
            }
            head => {
                above.retain(|bone| Some(*bone) != head);
                above
            }
        };
        let mut helpers = Vec::new();
        for (bone, label) in self.labels.iter().enumerate().filter(|(_, l)| l.helps) {
            let side = label.side.map(|side| &sides[side]);
            let part = side.zip(label.about).and_then(|(side, about)| match about {
                Word::UpperArm => Some(side.arm[0]),
                Word::LowerArm => Some(side.arm[1]),
                Word::UpperLeg => Some(side.leg[0]),
                Word::LowerLeg => Some(side.leg[1]),
                _ => None,
            });
            helpers.extend(part.map(|part| (bone, part)));
        }
        Some(Body {
            helpers,
            hips,
            spine,
            neck,
            head,
            sides,
        })
    }

    /// Whether the shape is that of a person who stands, with left and right where
    /// they belong. Some animals have the names of one.
    fn stands(&self, body: &Body) -> bool {
        let [left, right] = &body.sides;
        let middle = |[a, b]: [usize; 2]| (self.at(a) + self.at(b)) * 0.5;
        let upright = |way: Vec3| way.y > way.length() * 0.7;
        let arms = [left.arm[0], right.arm[0]];
        let legs = [left.leg[0], right.leg[0]];
        let sides = [left, right];
        let legs_down = sides.iter().all(|side| {
            let [upper, _, foot] = side.leg;
            upright(self.at(upper) - self.at(foot))
        });
        let across = |[a, b]: [usize; 2]| (self.at(a) - self.at(b)).with_y(0.0);
        let (arms_across, legs_across) = (across(arms), across(legs));
        let agree = arms_across.dot(legs_across) > 0.0;
        // Toes point ahead, unless left and right are the wrong way around.
        let ahead = legs_across.cross(Vec3::Y).normalize_or_zero();
        let toes = sides.iter().filter_map(|side| {
            let toes = self.at(side.toes?) - self.at(side.leg[2]);
            Some(toes.normalize_or_zero().dot(ahead))
        });
        upright(middle(arms) - middle(legs)) && legs_down && agree && toes.sum::<f32>() > -0.4
    }
}

impl Body {
    /// `None` when it isn't a person, or the names say too little. At least the
    /// hips, both parts of each arm and leg, and the feet have to be there.
    pub fn find(bones: &Skeleton<'_>) -> Option<Self> {
        let search = Search::new(bones);
        let body = search.body()?;
        let mut seen = std::collections::HashSet::new();
        let once = body.parts().iter().all(|(bone, _)| seen.insert(*bone));
        (once && search.stands(&body)).then_some(body)
    }

    /// The last of the spine, or the hips.
    pub fn chest(&self) -> usize {
        self.spine.last().copied().unwrap_or(self.hips)
    }

    /// Every part, and the one it is on. That comes before it.
    pub fn parts(&self) -> Vec<(usize, Option<usize>)> {
        fn run(all: &mut Vec<(usize, Option<usize>)>, on: usize, parts: &[usize]) -> usize {
            let mut on = on;
            for part in parts {
                all.push((*part, Some(on)));
                on = *part;
            }
            on
        }
        let mut all = vec![(self.hips, None)];
        let chest = run(&mut all, self.hips, &self.spine);
        let neck = run(&mut all, chest, &self.neck);
        run(&mut all, neck, self.head.as_slice());
        for side in &self.sides {
            let on = run(&mut all, chest, side.collar.as_slice());
            let on = run(&mut all, on, &side.arm);
            let on = run(&mut all, on, side.hand.as_slice());
            for finger in &side.fingers {
                run(&mut all, on, finger);
            }
            let on = run(&mut all, self.hips, &side.leg);
            run(&mut all, on, side.toes.as_slice());
        }
        all
    }
}
