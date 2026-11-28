//! Lab-local planar experiment; no renderer or public material abstraction.
use super::{line, math, text, Canvas, Color, FillRule, Input, Path, PointerButton, World, V};
#[derive(Clone, Debug, PartialEq)]
pub struct Bench {
    pub degrees: f64,
    pub index: f64,
    pub reverse: bool,
    drag: Option<(f32, f64)>,
}
impl Default for Bench {
    fn default() -> Self {
        Self {
            degrees: 35.0,
            index: 1.5,
            reverse: false,
            drag: None,
        }
    }
}
impl Bench {
    pub fn release(&mut self) {
        self.drag = None;
    }
    pub fn key(&mut self, ch: char) {
        match ch {
            'r' => *self = Self::default(),
            'm' => self.reverse = !self.reverse,
            'i' => self.index = if self.index == 1.0 { 1.5 } else { 1.0 },
            '[' => self.index = (self.index - 0.05).max(1.0),
            ']' => self.index = (self.index + 0.05).min(2.0),
            'a' => self.degrees = (self.degrees - 1.0).max(0.0),
            'd' => self.degrees = (self.degrees + 1.0).min(90.0),
            _ => {}
        }
    }
    pub fn pointer(&mut self, input: &Input) {
        if input.pointer.pressed && input.pointer.button == PointerButton::Left {
            if let Some([x, y]) = input.pointer.press_at {
                if y > 100.0 {
                    self.drag = Some((x, self.degrees));
                }
            }
        }
        if input.pointer.down {
            if let Some((x, degrees)) = self.drag {
                self.degrees =
                    (degrees + (input.pointer.position[0] - x) as f64 / 5.0).clamp(0.0, 90.0);
            }
        } else {
            self.release();
        }
    }
    fn indices(&self) -> (f64, f64) {
        if self.reverse {
            (self.index, 1.0)
        } else {
            (1.0, self.index)
        }
    }
}
fn arrow(c: &mut Canvas, a: V, b: V, color: Color) {
    line(c, a, b, color, 3.0);
    let d = (b - a).unit().unwrap();
    let tip = a + (b - a) * 0.65;
    let side = V(-d.1, d.0);
    line(c, tip, tip - d * 12.0 + side * 6.0, color, 2.0);
    line(c, tip, tip - d * 12.0 - side * 6.0, color, 2.0);
}
pub fn paint(c: &mut Canvas, w: &World, bench: &Bench) {
    text(c,w,30.0,62.0,15.0,"Drag: incidence   A/D: −/+1°   [ / ]: IOR −/+0.05   M: media direction   I: match   R: reset");
    let hit = V(530.0, 365.0);
    let (n1, n2) = bench.indices();
    let theta = bench.degrees.to_radians();
    let d = V(theta.sin(), theta.cos());
    let result = math::interface(d, V(0.0, -1.0), n1, n2).unwrap();
    let incident = Color::rgb(0.97, 0.96, 0.80);
    let reflected = Color::rgb(1.0, 0.60, 0.30);
    let transmitted = Color::rgb(0.25, 0.85, 1.0);
    c.fill(
        Path::polygon(&[
            [30.0, 365.0],
            [1070.0, 365.0],
            [1070.0, 615.0],
            [30.0, 615.0],
        ]),
        Color::rgb(0.045, 0.10, 0.14),
        FillRule::NonZero,
    );
    line(
        c,
        V(30.0, 365.0),
        V(1070.0, 365.0),
        Color::rgb(0.4, 0.6, 0.7),
        1.5,
    );
    for y in (115..610).step_by(16) {
        line(
            c,
            V(530.0, y as f64),
            V(530.0, (y + 8) as f64),
            Color::rgb(0.32, 0.43, 0.50),
            1.0,
        );
    }
    text(c, w, 540.0, 110.0, 14.0, "normal");
    text(
        c,
        w,
        35.0,
        110.0,
        17.0,
        format!("Incident medium n₁ = {n1:.2}"),
    );
    text(c, w, 35.0, 580.0, 17.0, format!("Exit medium n₂ = {n2:.2}"));
    // Fixed widths are deliberately NOT a power encoding. At zero R the
    // geometrical reflection direction remains useful as a dashed reference.
    arrow(c, hit - d * 240.0, hit, incident);
    if result.reflectance > 0.0 {
        arrow(c, hit, hit + result.reflected * 240.0, reflected);
    } else {
        for i in (0..240).step_by(16) {
            line(
                c,
                hit + result.reflected * i as f64,
                hit + result.reflected * (i + 7) as f64,
                Color::rgb(0.30, 0.25, 0.22),
                1.0,
            );
        }
    }
    if let Some(t) = result.transmitted {
        // At exact grazing/critical incidence a zero-normal component lies
        // on the boundary. Draw the genuine tangent, never invent a crossing.
        arrow(c, hit, hit + t * 240.0, transmitted);
    }
    text(c, w, 35.0, 150.0, 16.0, "Incident: ivory · 100% power");
    text(
        c,
        w,
        720.0,
        150.0,
        16.0,
        format!("Reflected: orange · {:.2}%", result.reflectance * 100.0),
    );
    text(
        c,
        w,
        720.0,
        550.0,
        16.0,
        if result.transmitted.is_some() {
            format!("Transmitted: cyan · {:.2}%", result.transmittance * 100.0)
        } else {
            "TIR — no transmitted ray".into()
        },
    );
    text(
        c,
        w,
        30.0,
        630.0,
        17.0,
        format!(
            "Incidence {:.2}°   Reflection {:.2}°   Transmission {}   Critical {}",
            bench.degrees,
            result.reflected.0.atan2(-result.reflected.1).to_degrees(),
            result
                .transmitted
                .map(|t| format!("{:.2}°", t.0.atan2(t.1).to_degrees()))
                .unwrap_or_else(|| "none (TIR)".into()),
            math::critical_angle(n1, n2)
                .map(|a| format!("{:.2}°", a.to_degrees()))
                .unwrap_or_else(|| "none".into())
        ),
    );
    // Linear power meter, independent of ray visibility/width.
    let split = 30.0 + 600.0 * result.reflectance as f32;
    c.fill(
        Path::polygon(&[[30.0, 665.0], [split, 665.0], [split, 680.0], [30.0, 680.0]]),
        reflected,
        FillRule::NonZero,
    );
    c.fill(
        Path::polygon(&[
            [split, 665.0],
            [630.0, 665.0],
            [630.0, 680.0],
            [split, 680.0],
        ]),
        transmitted,
        FillRule::NonZero,
    );
    text(
        c,
        w,
        650.0,
        660.0,
        15.0,
        format!(
            "Power R {:.2}% / T {:.2}%",
            result.reflectance * 100.0,
            result.transmittance * 100.0
        ),
    );
    text(c,w,30.0,700.0,14.0,"Fixed ray width ≠ power · meter is linear power · dashed reflection = 0% · angles from normal");
}
