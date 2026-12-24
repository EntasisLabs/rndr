//! Light or dark, chosen by the app or followed from the desktop.

use rndr_core::{publish_system_appearance, Label, SystemAppearance};
use rndr_kit::{view, Appearance, Cx, Harness, UiConsumer, View};
use rndr_ui::{Token, UiTheme};

struct Hello;

impl UiConsumer for Hello {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Column {
            greeting: Text("Hello"),
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

fn desktop(ui: &mut Harness<Hello>, dark: Option<bool>) {
    let prefers = SystemAppearance {
        dark,
        ..SystemAppearance::default()
    };
    publish_system_appearance(ui.app().world_mut(), prefers);
    ui.frame();
}

/// Whether the theme is dark, and the greeting is in that theme's ink.
fn dark(ui: &mut Harness<Hello>) -> bool {
    let world = ui.app().world();
    let theme = world.resource::<UiTheme>().unwrap().clone();
    let text = rndr_kit::entity::<Hello>(world, "greeting").unwrap();
    let ink = world.get::<Label>(text).and_then(|l| l.color);
    assert_eq!(
        ink,
        Some(theme.color(Token::Text)),
        "the text follows the theme"
    );
    theme.appearance == rndr_ui::Appearance::Dark
}

#[test]
fn the_system_appearance_follows_the_desktop_as_it_changes() {
    let mut ui = Harness::new(Hello);
    ui.appearance(Appearance::System);
    assert!(!dark(&mut ui), "no preference is light");
    desktop(&mut ui, Some(true));
    assert!(dark(&mut ui));
    desktop(&mut ui, Some(false));
    assert!(!dark(&mut ui));
    desktop(&mut ui, None);
    assert!(!dark(&mut ui));
}

#[test]
fn a_chosen_appearance_ignores_the_desktop() {
    let mut ui = Harness::new(Hello);
    desktop(&mut ui, Some(true));
    ui.appearance(Appearance::Light);
    assert!(!dark(&mut ui));
    desktop(&mut ui, Some(false));
    desktop(&mut ui, Some(true));
    assert!(!dark(&mut ui), "still light");

    ui.appearance(Appearance::Dark);
    assert!(dark(&mut ui));
    desktop(&mut ui, Some(false));
    assert!(dark(&mut ui), "still dark");

    // Back to following: the desktop prefers light now.
    ui.appearance(Appearance::System);
    assert!(!dark(&mut ui));
}
