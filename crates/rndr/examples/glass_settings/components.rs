//! Composable example-local glass widgets. Geometry is shared by mounting,
//! rendering and the material pass; the Appearance page has no duplicate faces.
use super::{paint, widgets::*, *};
use rndr_paint::{Canvas, FillRule, Path, SceneLayer};
#[derive(Clone, Copy)]
pub struct GlassSlider {
    pub surface: GlassSurface,
    pub label: &'static str,
    pub initial: f32,
}
impl GlassSlider {
    pub fn track(self) -> Rect {
        let r = self.surface.rect;
        rect(r.x + 18.0, r.y + r.h - 50.0, r.w - 36.0, 32.0)
    }
    pub fn mount(self, w: &mut World, parent: Entity) -> Entity {
        slider(
            w,
            parent,
            self.track(),
            self.label,
            Slider::new(self.initial, 0.0, 100.0, 1.0),
        )
    }
    pub fn paint(self, c: &mut Canvas, w: &World, control: Entity, colors: Colors) {
        let r = self.surface.rect;
        paint::text(c, w, [r.x + 20.0, r.y + 19.0], 15.0, colors.ink, self.label);
        paint::text(
            c,
            w,
            [r.x + r.w - 72.0, r.y + 20.0],
            12.0,
            colors.secondary,
            format!("{}%", w.get::<Slider>(control).unwrap().value as u32),
        );
        paint::paint_slider(c, w, control, self.track(), colors.accent, colors.dark);
    }
}
#[derive(Clone, Copy)]
pub struct GlassToggle {
    pub surface: GlassSurface,
    pub label: &'static str,
    pub on_detail: &'static str,
    pub off_detail: &'static str,
    pub initial: bool,
}
impl GlassToggle {
    pub fn mount(self, w: &mut World, parent: Entity) -> Entity {
        toggle(w, parent, self.surface.rect, self.label, self.initial)
    }
    fn caption_origin(self) -> [f32; 2] {
        [self.surface.rect.x + 20.0, self.surface.rect.y + 17.0]
    }

    pub(super) fn paint_caption_scrim(self, c: &mut Canvas, dark: bool) {
        let [x, y] = self.caption_origin();
        // Feather only this ink backing. The live image, switch and glyphs
        // never enter the blur group. Leave the rest of the card exposed.
        let color = if dark {
            Color::rgba(0.07, 0.08, 0.10, 0.93)
        } else {
            Color::rgba(0.98, 0.98, 0.99, 0.90)
        };
        c.push_layer(SceneLayer::default().with_blur(2.5));
        c.fill(
            Path::round_rect(rect(x - 6.0, y - 4.0, 167.0, 51.0), 10.0),
            color,
            FillRule::NonZero,
        );
        c.pop_layer();
    }

    pub(super) fn paint_caption(self, c: &mut Canvas, w: &World, on: bool, colors: Colors) {
        let [x, y] = self.caption_origin();
        paint::text(c, w, [x, y], 14.0, colors.ink, self.label);
        paint::text(
            c,
            w,
            [x, y + 24.0],
            11.0,
            colors.secondary,
            if on { self.on_detail } else { self.off_detail },
        );
    }

    pub fn paint(self, c: &mut Canvas, w: &World, control: Entity, colors: Colors) {
        let r = self.surface.rect;
        let on = w.get::<Toggle>(control).unwrap().on;
        self.paint_caption(c, w, on, colors);
        paint::paint_switch(
            c,
            rect(r.x + r.w - 68.0, r.y + 24.0, 48.0, 28.0),
            on,
            colors.accent,
        );
    }
}
#[derive(Clone, Copy)]
pub struct CompactPlayer {
    pub surface: GlassSurface,
    pub subtitle: &'static str,
}
pub struct PlayerControls {
    pub previous: Entity,
    pub play: Entity,
    pub next: Entity,
    pub scrub: Entity,
}
impl CompactPlayer {
    pub fn scrub(self) -> Rect {
        let r = self.surface.rect;
        rect(r.x + 18.0, r.y + 108.0, r.w - 36.0, 30.0)
    }
    pub fn mount(
        self,
        w: &mut World,
        parent: Entity,
        player: &Player,
        handler: fn(&mut World, Entity),
    ) -> PlayerControls {
        let r = self.surface.rect;
        PlayerControls {
            previous: button(
                w,
                parent,
                rect(r.x + 86.0, r.y + 68.0, 40.0, 36.0),
                "Previous demo track",
                handler,
            ),
            play: button(
                w,
                parent,
                rect(r.x + 130.0, r.y + 64.0, 46.0, 42.0),
                "Play demo playback",
                handler,
            ),
            next: button(
                w,
                parent,
                rect(r.x + 180.0, r.y + 68.0, 40.0, 36.0),
                "Next demo track",
                handler,
            ),
            scrub: slider(
                w,
                parent,
                self.scrub(),
                "Demo playback position in seconds",
                Slider::new(player.position, 0.0, player.duration, 1.0),
            ),
        }
    }
    pub fn paint(self, c: &mut Canvas, w: &World, scrub: Entity, player: &Player, colors: Colors) {
        let r = self.surface.rect;
        c.fill(
            Path::round_rect(rect(r.x + 18.0, r.y + 18.0, 42.0, 42.0), 9.0),
            Color::rgb(0.19, 0.42, 0.56),
            FillRule::NonZero,
        );
        c.fill(
            Path::round_rect(rect(r.x + 32.0, r.y + 24.0, 20.0, 30.0), 10.0),
            Color::rgb(0.85, 0.54, 0.29),
            FillRule::NonZero,
        );
        // Bound custom metadata to the face, independently of the page width.
        c.push_layer(rndr_paint::SceneLayer::scissor(rect(
            r.x + 72.0,
            r.y + 16.0,
            r.w - 90.0,
            48.0,
        )));
        paint::text(
            c,
            w,
            [r.x + 72.0, r.y + 18.0],
            13.0,
            colors.ink,
            &player.titles[player.track],
        );
        paint::text(
            c,
            w,
            [r.x + 72.0, r.y + 40.0],
            11.0,
            colors.secondary,
            self.subtitle,
        );
        c.pop_layer();
        paint::text(c, w, [r.x + 97.0, r.y + 77.0], 15.0, colors.ink, "|‹");
        c.fill(
            Path::round_rect(rect(r.x + 130.0, r.y + 64.0, 46.0, 42.0), 21.0),
            Color::rgba(0.5, 0.5, 0.5, 0.16),
            FillRule::NonZero,
        );
        paint::text(
            c,
            w,
            [r.x + 146.0, r.y + 75.0],
            16.0,
            colors.ink,
            if player.playing { "Ⅱ" } else { "▶" },
        );
        paint::text(c, w, [r.x + 191.0, r.y + 77.0], 15.0, colors.ink, "›|");
        paint::paint_slider(c, w, scrub, self.scrub(), colors.accent, colors.dark);
        paint::text(
            c,
            w,
            [r.x + 22.0, r.y + 136.0],
            10.0,
            colors.secondary,
            format!(
                "{}:{:02}",
                player.position as u32 / 60,
                player.position as u32 % 60
            ),
        );
        paint::text(
            c,
            w,
            [r.x + r.w - 44.0, r.y + 136.0],
            10.0,
            colors.secondary,
            format!(
                "{}:{:02}",
                player.duration as u32 / 60,
                player.duration as u32 % 60
            ),
        );
    }
}
#[derive(Clone, Copy)]
pub struct NotificationCard {
    pub surface: GlassSurface,
    pub source: &'static str,
}
impl NotificationCard {
    pub fn mount(
        self,
        w: &mut World,
        parent: Entity,
        notice: &Notification,
        handler: fn(&mut World, Entity),
    ) -> Entity {
        let r = self.surface.rect;
        let group = absolute(w, parent, r);
        w.insert(group, AccessMark(AccessRole::Group));
        w.insert(
            group,
            Semantics {
                name: Some(notice.title.clone()),
                description: format!(
                    "{}: {}. Demo notification, not delivered by the OS.",
                    self.source, notice.body
                ),
                readonly: false,
            },
        );
        button(
            w,
            group,
            rect(r.w - 42.0, 8.0, 32.0, 32.0),
            "Dismiss demo notification",
            handler,
        )
    }
    pub fn paint(self, c: &mut Canvas, w: &World, notice: &Notification, colors: Colors) {
        if !notice.visible {
            return;
        }
        let r = self.surface.rect;
        paint::text(
            c,
            w,
            [r.x + 20.0, r.y + 16.0],
            10.0,
            colors.secondary,
            format!("{}   /   NOTIFICATION {}", self.source, notice.count),
        );
        paint::text(
            c,
            w,
            [r.x + r.w - 32.0, r.y + 14.0],
            16.0,
            colors.secondary,
            "×",
        );
        c.push_layer(rndr_paint::SceneLayer::scissor(rect(
            r.x + 20.0,
            r.y + 36.0,
            r.w - 40.0,
            r.h - 42.0,
        )));
        paint::text(
            c,
            w,
            [r.x + 20.0, r.y + 38.0],
            14.0,
            colors.ink,
            &notice.title,
        );
        paint::text(
            c,
            w,
            [r.x + 20.0, r.y + 64.0],
            12.0,
            colors.secondary,
            &notice.body,
        );
        c.pop_layer();
    }
}
#[derive(Clone, Copy)]
pub struct Colors {
    pub ink: Color,
    pub secondary: Color,
    pub accent: Color,
    pub dark: bool,
}
