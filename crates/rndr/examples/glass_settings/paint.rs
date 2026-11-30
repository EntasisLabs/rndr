//! Quiet shell, real article backdrop, then sharp component foregrounds.
use super::*;
use rndr_paint::{Affine, Canvas, CanvasPainter, FillRule, Path, SceneLayer, Stroke, TextSource};
fn rounded(c: &mut Canvas, r: Rect, radius: f32, color: Color) {
    c.fill(Path::round_rect(r, radius), color, FillRule::NonZero);
}
fn line(c: &mut Canvas, r: Rect, color: Color) {
    rounded(c, r, 0.0, color);
}
pub(super) fn text(
    c: &mut Canvas,
    w: &World,
    p: [f32; 2],
    size: f32,
    color: Color,
    s: impl Into<String>,
) {
    let size = size.max(12.0);
    c.text(
        w,
        TextSource {
            text: s.into(),
            style: TextStyle {
                size,
                weight: if size <= 14.0 { 500 } else { 400 },
                ..Default::default()
            },
            spans: vec![],
            max_width: W - p[0] - 50.0,
            origin: p,
            color,
        },
    );
}
pub(super) fn palette(is_dark: bool) -> (Color, Color, Color, Color) {
    if is_dark {
        (
            Color::rgb(0.105, 0.11, 0.125),
            Color::rgb(0.155, 0.16, 0.175),
            Color::rgb(0.94, 0.945, 0.96),
            Color::rgb(0.62, 0.64, 0.68),
        )
    } else {
        (
            Color::rgb(0.94, 0.945, 0.955),
            Color::rgb(0.99, 0.99, 0.995),
            Color::rgb(0.12, 0.14, 0.18),
            Color::rgb(0.40, 0.43, 0.48),
        )
    }
}
fn begin(c: &mut Canvas, w: &World) {
    let d = w.resource::<Demo>().unwrap();
    let r = w.get::<Rect>(d.content).copied().unwrap_or_default();
    c.push_transform(Affine::translate(r.x, r.y));
}
pub struct Backdrop;
impl CanvasPainter for Backdrop {
    fn paint(&self, w: &World, c: &mut Canvas) {
        begin(c, w);
        let d = w.resource::<Demo>().unwrap();
        let is_dark = dark(w);
        let (bg, group, ink, muted) = palette(is_dark);
        rounded(c, rect(0.0, 0.0, W, H), 0.0, bg);
        text(c, w, [50.0, 32.0], 28.0, ink, "Appearance");
        text(
            c,
            w,
            [50.0, 68.0],
            13.0,
            muted,
            "Make a little space for your own point of view.",
        );
        rounded(c, rect(50.0, 88.0, 660.0, 116.0), 14.0, group);
        // Original, self-contained miniature landscape thumbnails, not screenshots.
        for i in 0..3 {
            let x = 66.0 + i as f32 * 218.0;
            let r = rect(x, 98.0, 192.0, 66.0);
            rounded(
                c,
                r,
                8.0,
                if i == 0 {
                    Color::rgb(0.70, 0.80, 0.94)
                } else {
                    Color::rgb(0.12, 0.19, 0.32)
                },
            );
            c.push_layer(SceneLayer::clip_round_rect(r, 8.0));
            if i == 2 {
                rounded(
                    c,
                    rect(x, 98.0, 96.0, 66.0),
                    0.0,
                    Color::rgb(0.70, 0.80, 0.94),
                );
            }
            rounded(
                c,
                rect(x + 12.0, 136.0, 168.0, 54.0),
                28.0,
                Color::rgb(0.23, 0.43, 0.59),
            );
            rounded(
                c,
                rect(x + 66.0, 122.0, 164.0, 76.0),
                38.0,
                Color::rgb(0.39, 0.59, 0.68),
            );
            rounded(
                c,
                rect(x + 14.0, 110.0, 54.0, 36.0),
                7.0,
                Color::rgba(1.0, 1.0, 1.0, 0.60),
            );
            c.pop_layer();
            text(
                c,
                w,
                [x + 72.0, 176.0],
                13.0,
                ink,
                ["Light", "Dark", "Auto"][i],
            );
            if d.appearance == [Appearance::Light, Appearance::Dark, Appearance::Auto][i] {
                c.stroke(
                    Path::round_rect(rect(x - 3.0, 95.0, 198.0, 72.0), 10.0),
                    ACCENTS[d.accent],
                    Stroke::solid(2.5),
                );
            }
        }
        text(c, w, [52.0, 214.0], 14.0, ink, "Liquid Glass");
        text(
            c,
            w,
            [494.0, 215.0],
            12.0,
            muted,
            "Live article · scroll to explore",
        );
        rounded(
            c,
            PREVIEW,
            18.0,
            if is_dark {
                Color::rgb(0.075, 0.09, 0.12)
            } else {
                Color::rgb(0.99, 0.975, 0.94)
            },
        );
        c.push_layer(SceneLayer::clip_round_rect(PREVIEW, 18.0));
        let offset = w.get::<Scroll>(d.article).unwrap().offset[1];
        c.push_transform(Affine::translate(0.0, offset));
        // Dense, genuinely shaped text. Scroll changes rendered pixels beneath glass.
        let article_ink = if is_dark {
            Color::rgb(0.52, 0.58, 0.65)
        } else {
            Color::rgb(0.34, 0.38, 0.42)
        };
        text(
            c,
            w,
            [74.0, 252.0],
            11.0,
            muted,
            "FIELD NOTES    /    DESIGN & EVERYDAY LIFE",
        );
        text(
            c,
            w,
            [74.0, 278.0],
            25.0,
            article_ink,
            "The art of paying attention",
        );
        let prose = [
            "A quieter interface leaves room for the things that matter.",
            "Morning light moves slowly across the room. Outside, the city",
            "finds its rhythm: a bicycle, a conversation, a train in the distance.",
            "Good tools should feel like a window, not another wall between",
            "you and your work. Color can linger while the details fall away.",
            "There is pleasure in small choices: a song, a page, a moment",
            "without interruption. Leave a little room for something new.",
        ];
        for section in 0..8 {
            let y = 320.0 + section as f32 * 152.0;
            if section % 2 == 0 {
                rounded(
                    c,
                    rect(72.0, y, 636.0, 48.0),
                    12.0,
                    Color::rgb(0.20, 0.42, 0.55),
                );
                rounded(
                    c,
                    rect(296.0, y - 6.0, 176.0, 60.0),
                    30.0,
                    Color::rgb(0.75, 0.39, 0.23),
                );
                rounded(
                    c,
                    rect(520.0, y + 4.0, 120.0, 45.0),
                    22.0,
                    Color::rgb(0.36, 0.57, 0.43),
                );
            }
            for (j, s) in prose.iter().enumerate() {
                text(
                    c,
                    w,
                    [74.0, y + 12.0 + j as f32 * 19.0],
                    13.0,
                    article_ink,
                    *s,
                );
            }
        }
        c.pop_transform();
        c.pop_layer();
        text(c, w, [72.0, 584.0], 12.0, muted, "Clear");
        text(c, w, [646.0, 584.0], 12.0, muted, "Tinted");
        text(
            c,
            w,
            [72.0, 642.0],
            12.0,
            muted,
            "Softened detail, live color. Drag the material; the labels stay sharp.",
        );
        text(c, w, [52.0, 676.0], 14.0, ink, "Theme");
        rounded(c, rect(50.0, 698.0, 660.0, 164.0), 14.0, group);
        text(c, w, [70.0, 716.0], 14.0, ink, "Accent color");
        line(
            c,
            rect(70.0, 752.0, 620.0, 1.0),
            Color::rgba(0.5, 0.5, 0.5, 0.20),
        );
        text(c, w, [70.0, 778.0], 14.0, ink, "Reduce motion");
        text(
            c,
            w,
            [70.0, 798.0],
            11.0,
            muted,
            if d.reduced {
                "On · system preference always wins"
            } else {
                "No automatic scenery movement"
            },
        );
        line(
            c,
            rect(70.0, 818.0, 620.0, 1.0),
            Color::rgba(0.5, 0.5, 0.5, 0.20),
        );
        text(c, w, [70.0, 835.0], 14.0, ink, "Notifications");
        text(
            c,
            w,
            [52.0, 882.0],
            12.0,
            muted,
            "Demo transport only · no audio service, network or OS notifications",
        );
        text(
            c,
            w,
            [52.0, 905.0],
            11.0,
            muted,
            "Tab to navigate · arrows to adjust · Space to activate · scroll the article or page",
        );
        c.pop_transform();
    }
}
pub(super) fn paint_slider(
    c: &mut Canvas,
    w: &World,
    entity: Entity,
    origin: Rect,
    accent: Color,
    dark: bool,
) {
    let s = *w.get::<Slider>(entity).unwrap();
    let x = origin.x + 10.0;
    let y = origin.y + origin.h * 0.5;
    rounded(
        c,
        rect(x, y - 2.5, origin.w - 20.0, 5.0),
        2.5,
        if dark {
            Color::rgba(1.0, 1.0, 1.0, 0.20)
        } else {
            Color::rgba(0.0, 0.0, 0.0, 0.16)
        },
    );
    rounded(
        c,
        rect(x, y - 2.5, (origin.w - 20.0) * s.fraction(), 5.0),
        2.5,
        accent,
    );
    let knob = x + (origin.w - 20.0) * s.fraction();
    rounded(
        c,
        rect(knob - 8.0, y - 7.0, 16.0, 18.0),
        8.0,
        Color::rgba(0.0, 0.0, 0.0, 0.16),
    );
    rounded(
        c,
        rect(knob - 8.0, y - 9.0, 16.0, 18.0),
        8.0,
        Color::rgb(0.98, 0.985, 0.99),
    );
}
pub(super) fn paint_switch(c: &mut Canvas, r: Rect, on: bool, accent: Color) {
    rounded(
        c,
        r,
        r.h * 0.5,
        if on {
            accent
        } else {
            Color::rgb(0.40, 0.42, 0.46)
        },
    );
    rounded(
        c,
        rect(
            r.x + if on { r.w - r.h + 3.0 } else { 3.0 },
            r.y + 3.0,
            r.h - 6.0,
            r.h - 6.0,
        ),
        r.h * 0.5,
        Color::rgb(0.98, 0.99, 1.0),
    );
}
fn label_button(c: &mut Canvas, w: &World, r: Rect, label: &str, ink: Color, fill: Color) {
    rounded(c, r, 9.0, fill);
    text(c, w, [r.x + 12.0, r.y + 10.0], 12.0, ink, label);
}
pub(super) fn foreground_colors(dark: bool, accent: Color) -> components::Colors {
    components::Colors {
        ink: palette(dark).2,
        secondary: if dark {
            Color::rgb(0.85, 0.87, 0.90)
        } else {
            Color::rgb(0.26, 0.29, 0.34)
        },
        accent,
        dark,
    }
}

pub struct Foreground;
impl CanvasPainter for Foreground {
    fn paint(&self, w: &World, c: &mut Canvas) {
        let d = w.resource::<Demo>().unwrap();
        if d.no_foreground {
            return;
        }
        begin(c, w);
        let is_dark = dark(w);
        let colors = foreground_colors(is_dark, ACCENTS[d.accent]);
        let components::Colors { ink, accent, .. } = colors;
        SOUND.paint(c, w, d.volume, colors);
        // An independently painted caption treatment, not tint or roughness.
        // The opaque fallback already supplies a quiet background.
        if d.focus_scrim && w.has::<rndr::Material>(d.focus) {
            FOCUS.paint_caption_scrim(c, is_dark);
        }
        FOCUS.paint(c, w, d.focus, colors);
        MUSIC.paint(c, w, d.scrub, &d.player, colors);
        NOTICE.paint(c, w, &d.notification, colors);
        // Stable quiet inset around the shell's tuning slider also keeps the
        // foreground layer extent independent of the thumb's endpoint.
        rounded(c, rect(72.0, 598.0, 616.0, 36.0), 9.0, palette(is_dark).1);
        paint_slider(
            c,
            w,
            d.strength,
            rect(72.0, 600.0, 616.0, 32.0),
            accent,
            is_dark,
        );
        for (i, color) in ACCENTS.iter().enumerate() {
            let r = rect(394.0 + i as f32 * 48.0, 710.0, 24.0, 24.0);
            rounded(c, r, 12.0, *color);
            if d.accent == i {
                c.stroke(
                    Path::round_rect(rect(r.x - 4.0, r.y - 4.0, 32.0, 32.0), 16.0),
                    ink,
                    Stroke::solid(1.5),
                );
            }
        }
        paint_switch(
            c,
            rect(638.0, 777.0, 48.0, 28.0),
            w.get::<Toggle>(d.motion).unwrap().on,
            accent,
        );
        label_button(
            c,
            w,
            rect(514.0, 824.0, 172.0, 36.0),
            "Show notification",
            ink,
            Color::rgba(0.5, 0.5, 0.5, 0.16),
        );
        // Keyboard/AT cue is separate from glass, never permanently visible.
        if let Some(focus) = w.resource::<Focus>().and_then(|f| f.entity) {
            if focus_ring_visible(w, focus) && interaction_visible(w, focus) {
                if let Some(r) = w.get::<Rect>(focus) {
                    let content = w.get::<Rect>(d.content).unwrap();
                    c.stroke(
                        Path::round_rect(
                            rect(
                                r.x - content.x - 3.0,
                                r.y - content.y - 3.0,
                                r.w + 6.0,
                                r.h + 6.0,
                            ),
                            10.0,
                        ),
                        accent,
                        Stroke::solid(3.0),
                    );
                }
            }
        }
        c.pop_transform();
    }
}
