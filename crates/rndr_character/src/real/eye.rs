//! The picture of an eye.

use glam::{Vec3, Vec4};

use super::canvas::Canvas;
use super::{noise, ramp, rough_noise, Chance};

/// How far from the middle of the picture the iris goes. `viewport.wgsl` has it too.
pub(crate) const IRIS: f32 = 0.235;
const SIZE: usize = 384;

/// How far from the middle a place of the eye is, by how many degrees it is off the way it
/// looks.
pub(crate) fn off_middle(degrees: f32) -> f32 {
    (degrees / 29.0 * IRIS).min(0.5)
}

/// An eye that looks out of the picture. `iris` is in linear light.
pub(crate) fn picture(iris: Vec3) -> crate::material::Picture {
    // Eyes are never as colourful as paint.
    let gray = Vec3::splat(iris.dot(Vec3::new(0.2126, 0.7152, 0.0722)));
    let iris = iris.lerp(gray, 0.32) * 0.62;
    let mut canvas = Canvas::new(SIZE, SIZE, Vec4::ONE);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let at = [x, y].map(|n| (n as f32 + 0.5) / SIZE as f32 - 0.5);
            let color = dot(at, iris);
            canvas.dots[y * SIZE + x] = color.extend(1.0);
        }
    }
    veins(&mut canvas);
    canvas.picture(true, false)
}

fn dot([x, y]: [f32; 2], iris: Vec3) -> Vec3 {
    let far = x.hypot(y);
    let around = Vec3::new(x, y, 0.0) / far.max(1e-4);
    let share = far / IRIS;
    // Pink where the lids meet, and in the shade of the upper one.
    let side = ramp(0.22, 0.48, x.abs());
    let white = Vec3::new(0.70, 0.66, 0.63).lerp(Vec3::new(0.62, 0.34, 0.30), side * 0.7);
    let white = white * (0.92 + 0.08 * rough_noise(Vec3::new(x, y, 0.0) * 14.0));

    // Fibres go from the pupil outwards, and are twisted a bit.
    let turned = around * 11.0 + Vec3::Z * share * 1.6;
    let fibres = noise(turned * 2.6 + Vec3::Z * share) * 0.6 + noise(turned * 6.0) * 0.4;
    let fibres = 0.45 + 1.15 * fibres * fibres * 1.6;
    // A lighter ring around the pupil, and a dark one at the rim.
    let wavy = share + 0.05 * (noise(around * 7.0) - 0.5);
    let ring = ramp(0.36, 0.44, wavy) * (1.0 - ramp(0.48, 0.68, wavy));
    let warm = iris * 1.35 + Vec3::new(0.07, 0.045, 0.015);
    let color = (iris * fibres * 1.25).lerp(warm * fibres, ring * 0.65);
    let color = color * (1.0 - 0.80 * ramp(0.70, 0.98, share));
    let pupil = 1.0 - ramp(0.32, 0.38, share);
    let color = color.lerp(Vec3::splat(0.004), pupil);

    let color = color.lerp(white, ramp(0.95, 1.06, share));
    let shade = 0.12 + 0.88 * ramp(-0.23, 0.05, y);
    color * shade * (1.0 - 0.25 * ramp(0.09, 0.18, y))
}

/// Thin red lines that come in from the sides.
fn veins(canvas: &mut Canvas) {
    let mut chance = Chance::new(91);
    for n in 0..34 {
        let side = if n % 2 == 0 { 1.0 } else { -1.0 };
        let mut at = [side * 0.5, chance.within(-0.32, 0.32)];
        let mut way = chance.within(-0.5, 0.5);
        let strong = chance.within(0.08, 0.24);
        let steps = chance.within(60.0, 170.0) as usize;
        for step in 0..steps {
            way += chance.within(-0.35, 0.35);
            at = [at[0] - side * 0.0016, at[1] + way * 0.0011];
            if at[0].hypot(at[1]) < IRIS * 1.12 {
                break;
            }
            let [x, y] = at.map(|n| ((n + 0.5) * SIZE as f32) as usize);
            if let Some(dot) = canvas.dots.get_mut(y * SIZE + x.min(SIZE - 1)) {
                let much = strong * (1.0 - step as f32 / steps as f32);
                *dot = dot.lerp(Vec4::new(0.45, 0.08, 0.06, 1.0), much);
            }
        }
    }
}
