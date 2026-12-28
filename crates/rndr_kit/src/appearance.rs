//! Light or dark: chosen by the app, or followed from the desktop as it
//! changes.

use rndr_core::{events, system_appearance, App, Schedule, SystemAppearanceChanged, World};
use rndr_ui::{apply_theme_bridge, UiTheme};

/// Whether the window is light or dark: `Shell::appearance`, or
/// [`Harness::appearance`](crate::Harness::appearance) in a test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    /// What the desktop prefers, following it when it changes. Light when
    /// the desktop states no preference.
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

/// What the app chose, for the system that follows the desktop.
#[derive(Clone, Copy)]
struct Chosen(Appearance);

/// Set the theme `appearance` asks for, and keep following the desktop when
/// it asks for that.
pub(crate) fn install(app: &mut App, appearance: Appearance) {
    let world = app.world_mut();
    let first = world.local::<Chosen>().is_none();
    world.insert_local(Chosen(appearance));
    apply(world);
    if first {
        app.add_system(Schedule::Update, follow);
    }
}

/// Each frame: when the desktop's preference changed and the app follows it.
fn follow(world: &mut World) {
    let following = matches!(world.local::<Chosen>(), Some(Chosen(Appearance::System)));
    if following && !events::<SystemAppearanceChanged>(world).is_empty() {
        apply(world);
    }
}

/// Put the chosen appearance in the theme, keeping the rest of it.
fn apply(world: &mut World) {
    let Some(&Chosen(chosen)) = world.local::<Chosen>() else {
        return;
    };
    let now = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let mut theme = now.clone();
    theme.appearance = match chosen {
        Appearance::Light => rndr_ui::Appearance::Light,
        Appearance::Dark => rndr_ui::Appearance::Dark,
        Appearance::System => match system_appearance(world).dark {
            Some(true) => rndr_ui::Appearance::Dark,
            Some(false) | None => rndr_ui::Appearance::Light,
        },
    };
    if theme != now {
        apply_theme_bridge(world, theme);
    }
}
