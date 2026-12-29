//! How someone is built, as numbers that can be changed one at a time.

use std::collections::BTreeMap;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::mesh::Weights;
use crate::near::Surface;
use crate::people::{People, SliderHead};

/// How someone is built: their body and their face, without what they wear.
///
/// Everyone is an adult. A number that is too far out counts as the nearest that isn't.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Build {
    /// From 0, a woman, to 1, a man.
    pub man: f32,
    /// In years, from 18 to 90.
    pub age: f32,
    /// From 0, for hardly any, to 1.
    pub muscle: f32,
    /// From 0, for very thin, to 1.
    pub weight: f32,
    /// How tall they are in metres, from 1.4 to 2.2.
    pub tall: f32,
    /// From 0, for odd proportions, to 1, for those of a statue.
    pub ideal: f32,
    /// How much of an African, an Asian and a European face they have. Only how these are
    /// to each other counts.
    pub looks: [f32; 3],
    /// Everything else, by the name of the [`Slider`]: from -1, less, to 1, more. What isn't
    /// here is 0.
    pub details: BTreeMap<String, f32>,
}

impl Default for Build {
    fn default() -> Self {
        Self {
            man: 0.5,
            age: 25.0,
            muscle: 0.5,
            weight: 0.5,
            tall: 1.72,
            ideal: 0.6,
            looks: [1.0; 3],
            details: BTreeMap::new(),
        }
    }
}

/// Something about a [`Build`] that can be less or more, by its name in [`Build::details`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider {
    /// What it is called.
    pub name: &'static str,
    /// What part of someone it is about: Body, Head, Eyes, Nose, Mouth or Ears.
    pub group: &'static str,
    /// The least that does something: -1, or 0 when it can't be less than usual.
    pub least: f32,
}

/// All that [`Build::details`] knows, in groups from the body to the ears.
pub fn sliders() -> impl Iterator<Item = Slider> {
    People::get().sliders.iter().map(|slider| Slider {
        name: &slider.name,
        group: &slider.group,
        least: if slider.less.is_some() { -1.0 } else { 0.0 },
    })
}

fn sane(number: f32, low: f32, high: f32, usual: f32) -> f32 {
    if number.is_finite() {
        number.clamp(low, high)
    } else {
        usual
    }
}

/// How much of the least, the middle and the most of something `share` is.
fn thirds(share: f32) -> [(&'static str, f32); 3] {
    let share = sane(share, 0.0, 1.0, 0.5) * 2.0;
    [
        ("min", (1.0 - share).max(0.0)),
        ("average", 1.0 - (share - 1.0).abs()),
        ("max", (share - 1.0).max(0.0)),
    ]
}

impl Build {
    /// Change one of [`Self::details`], or have it be as usual again with 0.
    pub fn set(&mut self, slider: &str, value: f32) {
        let value = sane(value, -1.0, 1.0, 0.0);
        if value == 0.0 {
            self.details.remove(slider);
        } else {
            self.details.insert(slider.to_owned(), value);
        }
    }

    /// One of [`Self::details`].
    pub fn detail(&self, slider: &str) -> f32 {
        self.details.get(slider).copied().unwrap_or(0.0)
    }

    /// Where every point of the data goes for them, in metres, with their soles on 0.
    pub(crate) fn points(&self, people: &People) -> Vec<Vec3> {
        let sexes = {
            let man = sane(self.man, 0.0, 1.0, 0.5);
            [("female", 1.0 - man), ("male", man)]
        };
        let ages = {
            let old = (sane(self.age, 18.0, 90.0, 25.0) - 25.0).max(0.0) / 65.0;
            [("young", 1.0 - old), ("old", old)]
        };
        let looks = self.looks.map(|much| sane(much, 0.0, f32::MAX, 0.0));
        let all: f32 = looks.iter().sum();
        let looks = if all > 0.0 && all.is_finite() {
            looks.map(|much| much / all)
        } else {
            [1.0 / 3.0; 3]
        };
        let ideal = sane(self.ideal, 0.0, 1.0, 0.5) * 2.0 - 1.0;

        let mut points = people.points.clone();
        let mut add = |shape: &str, much: f32| apply(&mut points, people.shape(shape), much);
        for (sex, a) in sexes {
            for (age, b) in ages {
                let part = a * b;
                for (muscle, c) in thirds(self.muscle) {
                    for (weight, d) in thirds(self.weight) {
                        let shape = format!("{sex}-{age}-{muscle}muscle-{weight}weight");
                        add(&shape, part * c * d);
                    }
                }
                for (name, much) in ["african", "asian", "caucasian"].iter().zip(looks) {
                    add(&format!("{name}-{sex}-{age}"), part * much);
                }
                add(&format!("{sex}-{age}-ideal"), part * ideal.max(0.0));
                add(&format!("{sex}-{age}-uncommon"), part * (-ideal).max(0.0));
            }
        }
        for slider in &people.sliders {
            let value = sane(self.detail(&slider.name), -1.0, 1.0, 0.0);
            if let Some(shape) = end(slider, value) {
                apply(&mut points, &people.shapes[shape].1, value.abs());
            }
        }

        // Someone tall isn't only larger, so first their legs and the like get longer.
        let tall = sane(self.tall, 1.4, 2.2, 1.72);
        let had = height(people, &points);
        let way = if tall < had { "min" } else { "max" };
        let mut other = points.clone();
        for (sex, a) in sexes {
            for (age, b) in ages {
                let shape = format!("{sex}-{age}-{way}height");
                apply(&mut other, people.shape(&shape), a * b);
            }
        }
        let could = height(people, &other);
        let along = ((tall - had) / (could - had)).clamp(0.0, 1.0);
        let along = if along.is_finite() { along } else { 0.0 };
        for (point, other) in points.iter_mut().zip(other) {
            *point = point.lerp(other, along);
        }
        let [low, high] = ends(people, &points);
        let grow = tall / (high - low);
        for point in &mut points {
            *point = (*point - Vec3::Y * low) * grow;
        }
        smooth_chest(people, &mut points);
        points
    }
}

fn end(slider: &SliderHead, value: f32) -> Option<usize> {
    match value {
        value if value < 0.0 => slider.less,
        value if value > 0.0 => slider.more,
        _ => None,
    }
}

fn apply(points: &mut [Vec3], shape: &[(u32, Vec3)], much: f32) {
    if much > 0.0 {
        for (point, by) in shape {
            points[*point as usize] += *by * much;
        }
    }
}

/// Nobody is seen without a top, so there is nothing but its shape to have there. Clothes
/// lie on it as they do on the plain top.
fn smooth_chest(people: &People, now: &mut [Vec3]) {
    // The data has a smooth suit around the body.
    let suit = people.whole("tights", now, |_| Weights::default());
    let out = suit.normals(now);
    let surface = Surface::new(&suit, |_| true);
    let mut points: Vec<u32> = people.mesh("body").iter().flatten().map(|c| c[0]).collect();
    points.sort_unstable();
    points.dedup();
    for point in points {
        let at = people.points[point as usize];
        let ramp = |from: f32, to: f32, n: f32| ((n - from) / (to - from)).clamp(0.0, 1.0);
        let much = ramp(0.25, 0.30, at.y)
            * ramp(0.475, 0.44, at.y)
            * ramp(0.03, 0.07, at.z)
            * ramp(0.17, 0.145, at.x.abs());
        let place = &mut now[point as usize];
        let Some(spot) = surface.nearest(*place).filter(|_| much > 0.0) else {
            continue;
        };
        let shares = surface.corners[spot.triangle]
            .iter()
            .zip(spot.shares.to_array());
        let out: Vec3 = shares.map(|(c, share)| out[c.0 as usize] * share).sum();
        *place = place.lerp(spot.at - out * 0.003, much);
    }
}

/// How low and how high a body goes.
fn ends(people: &People, points: &[Vec3]) -> [f32; 2] {
    let body = people.mesh("body").iter().flatten();
    body.fold([f32::INFINITY, f32::NEG_INFINITY], |[low, high], corner| {
        let y = points[corner[0] as usize].y;
        [low.min(y), high.max(y)]
    })
}

fn height(people: &People, points: &[Vec3]) -> f32 {
    let [low, high] = ends(people, points);
    high - low
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_is_as_tall_as_they_say() {
        let people = People::get();
        for tall in [1.4, 1.6, 1.72, 1.9, 2.2] {
            for man in [0.0, 1.0] {
                for (weight, age) in [(0.0, 18.0), (1.0, 80.0)] {
                    let build = Build {
                        man,
                        tall,
                        weight,
                        age,
                        ..Build::default()
                    };
                    let [low, high] = ends(people, &build.points(people));
                    assert!(low.abs() < 1e-4 && (high - tall).abs() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn numbers_without_sense_do_no_harm() {
        let people = People::get();
        let mut build = Build {
            man: f32::NAN,
            age: 3.0,
            muscle: 9.0,
            weight: f32::INFINITY,
            tall: -1.0,
            ideal: f32::NAN,
            looks: [f32::NAN, -1.0, 0.0],
            details: BTreeMap::new(),
        };
        build.details.insert("Nose size".into(), f32::NAN);
        build.details.insert("Tail".into(), 1.0);
        let points = build.points(people);
        assert!(points.iter().all(|p| p.is_finite()));
        let adult = Build {
            age: 18.0,
            ..build.clone()
        };
        assert_eq!(points, adult.points(people), "nobody is younger than that");
    }

    #[test]
    fn every_slider_does_something() {
        let people = People::get();
        let usual = Build::default();
        let before = usual.points(people);
        assert!(sliders().count() > 50);
        for slider in sliders() {
            for value in [slider.least, 1.0] {
                let mut build = usual.clone();
                build.set(slider.name, value);
                let same = build.points(people) == before;
                assert_eq!(same, value == 0.0, "{} at {value}", slider.name);
            }
        }
    }
}
