use rndr_core::{
    send, App, HeldKeys, Input, KeyCode, KeyEvent, Modifiers, NamedKey, Platform, WindowFocus,
};

fn app() -> App {
    let mut app = App::new();
    app.world_mut().insert_resource(Input::default());
    app.world_mut().insert_resource(HeldKeys::default());
    app
}

fn frame(app: &mut App, keys: &[KeyEvent]) {
    let input = app.world_mut().resource_mut::<Input>().unwrap();
    input.keys.clear();
    for key in keys {
        input.push_key(key.clone(), Platform::Mac);
    }
    app.update();
}

fn is_held(app: &App, code: KeyCode) -> bool {
    app.world().resource::<HeldKeys>().unwrap().contains(code)
}

const W: KeyCode = KeyCode::Letter('w');

fn press(ch: char) -> KeyEvent {
    KeyEvent::character(ch, Modifiers::new())
}

#[test]
fn a_key_is_held_from_its_press_to_its_release() {
    let mut app = app();
    let up = KeyEvent::named(NamedKey::ArrowUp, Modifiers::new());
    frame(&mut app, &[press('W'), up.clone()]);
    frame(&mut app, &[]);
    assert!(is_held(&app, W) && is_held(&app, KeyCode::ArrowUp));
    frame(&mut app, &[press('w').repeating(), up.released()]);
    assert!(is_held(&app, W) && !is_held(&app, KeyCode::ArrowUp));
    frame(&mut app, &[press('w').released()]);
    assert!(!is_held(&app, W));
}

#[test]
fn it_goes_by_the_place_of_a_key() {
    let mut app = app();
    frame(&mut app, &[press('z').with_code(W)]);
    assert!(is_held(&app, W) && !is_held(&app, KeyCode::Letter('z')));
}

#[test]
fn nothing_stays_held_when_its_release_can_be_missed() {
    let mut app = app();
    frame(&mut app, &[press('w')]);
    send(app.world_mut(), WindowFocus::Blurred);
    frame(&mut app, &[]);
    assert!(!is_held(&app, W));

    frame(&mut app, &[press('w')]);
    app.world_mut().resource_mut::<Input>().unwrap().super_key = true;
    frame(&mut app, &[]);
    assert!(!is_held(&app, W));
}

#[test]
fn the_queue_is_as_it_was_without_it() {
    let mut app = App::new();
    app.world_mut().insert_resource(Input::default());
    frame(&mut app, &[press('w'), press('w').released()]);
    let without = app.world().resource::<Input>().unwrap().keys.clone();
    app.world_mut().insert_resource(HeldKeys::default());
    frame(&mut app, &[press('w'), press('w').released()]);
    assert_eq!(app.world().resource::<Input>().unwrap().keys, without);
}
