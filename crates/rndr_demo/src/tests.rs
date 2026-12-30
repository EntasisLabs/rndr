use std::sync::PoisonError;

use rndr_kit::Harness;
use rndr_motion::SharedScene;
use rndr_paint::Canvas;

use super::*;

/// The whole of a picture, as text, without the graphics card.
fn picture(title: &'static Title, times: &[f32]) -> String {
    let mut stage = Harness::build(Cinema::default(), (640.0, 360.0), |world| {
        world.insert_resource(rndr_core::Viewport::new(640.0, 360.0));
    });
    let scene = SharedScene::default();
    let mut film = Projector::new(title, scene.clone());
    let world = stage.app().world();
    for at in times {
        film.show(*at, world);
    }
    let mut canvas = Canvas::new();
    film.draw(world, &mut canvas, [640.0, 360.0]);
    let scene = scene.lock().unwrap_or_else(PoisonError::into_inner);
    let things = scene
        .cubes
        .iter()
        .map(|cube| (cube.position, cube.rotation, cube.scale));
    let sparks = scene.sparks.iter().map(|spark| (spark.at, spark.size));
    let finite = things
        .clone()
        .all(|(at, turn, size)| at.is_finite() && turn.is_finite() && size.is_finite());
    assert!(finite, "{} has something nowhere at {times:?}", title.id);
    assert!(sparks
        .clone()
        .all(|(at, size)| at.is_finite() && size.is_finite()));
    let shown = things.len() + sparks.len() + canvas.scene().commands.len();
    assert!(shown > 20, "{} has nothing to see at {times:?}", title.id);
    let (camera, skins) = (scene.camera, scene.skins.len());
    format!(
        "{camera:?} {skins} {:?} {:?}",
        things.collect::<Vec<_>>(),
        sparks.collect::<Vec<_>>()
    )
}

#[test]
fn the_programme_is_in_order() {
    let mut ids: Vec<_> = PROGRAMME.iter().map(|title| title.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), PROGRAMME.len());
    for title in PROGRAMME {
        assert!((0.0..title.seconds).contains(&title.best), "{}", title.id);
        assert!(!title.line.is_empty() && !title.made_with.is_empty());
    }
}

/// So a video has the same pictures as the window, and a still the same as both.
#[test]
fn a_picture_is_the_same_whichever_way_it_is_reached() {
    for title in PROGRAMME {
        let wound = picture(title, &[title.best]);
        let watched = picture(title, &[title.best - 0.2, title.best - 0.1, title.best]);
        assert!(wound == watched, "{}", title.id);
        let back = picture(title, &[title.best + 3.0, title.best]);
        assert!(wound == back, "{}", title.id);
    }
}

#[test]
fn every_film_can_be_shown_from_its_first_picture_to_its_last() {
    for title in PROGRAMME {
        let times = (0..=8).map(|part| title.seconds * part as f32 / 8.0);
        for at in times {
            picture(title, &[at]);
        }
    }
}

#[test]
fn the_music_is_as_long_as_its_film_and_never_too_loud() {
    for title in PROGRAMME {
        let mut score = Score::new(title.seconds);
        (title.music)(&mut score);
        let sound = score.finish();
        let long = sound.len() as f32 / crate::score::RATE as f32;
        assert!((long - title.seconds).abs() < 0.1, "{}: {long}", title.id);
        let sides = sound.iter().flatten();
        let peak = sides
            .clone()
            .fold(0.0_f32, |peak, side| peak.max(side.abs()));
        assert!(sides.clone().all(|side| side.is_finite()));
        assert!((0.3..=1.0).contains(&peak), "{}: {peak}", title.id);
        assert!(
            sound.last().is_some_and(|last| last[0].abs() < 0.02),
            "{}",
            title.id
        );
    }
}

fn cinema() -> Harness<Cinema> {
    let mut ui = Harness::build(Cinema::default(), (1280.0, 720.0), |_| {});
    crate::cinema::run_in(ui.app());
    // They put things where they go.
    ui.frame();
    ui
}

#[test]
fn films_are_chosen_by_name_or_with_the_arrows() {
    let mut ui = cinema();
    assert_eq!(ui.screen().title().id, PROGRAMME[0].id);
    ui.run("key Right").unwrap();
    assert_eq!(ui.screen().title().id, PROGRAMME[1].id);
    ui.run("key Left\nkey Left").unwrap();
    assert_eq!(ui.screen().title().id, PROGRAMME[PROGRAMME.len() - 1].id);
    ui.run("press programme/films/each/2/name").unwrap();
    assert_eq!(ui.screen().title().id, PROGRAMME[2].id);
}

#[test]
fn a_film_starts_stops_and_ends() {
    let mut ui = cinema();
    ui.run("press programme/watch").unwrap();
    assert!(ui.screen().is_watching());
    assert!(ui.screen().at() < 0.1, "it starts at the beginning");
    ui.wait(500);
    assert!(ui.screen().at() > 0.4);
    ui.run("key Space").unwrap();
    let at = ui.screen().at();
    ui.wait(500);
    assert_eq!(ui.screen().at(), at, "it is stopped");
    ui.run("key Space").unwrap();
    ui.wait(100);
    assert!(ui.screen().at() > at);
    ui.run("key Escape").unwrap();
    assert!(!ui.screen().is_watching());
}

#[test]
fn a_poster_chooses_its_film_and_then_starts_it() {
    let mut ui = cinema();
    let click = |ui: &mut Harness<Cinema>| {
        ui.point("programme/films/each/4/poster").unwrap();
        let input = ui.app().world_mut().resource_mut::<rndr_core::Input>();
        input.unwrap().pointer.released = true;
        ui.frame();
    };
    click(&mut ui);
    assert_eq!(ui.screen().title().id, PROGRAMME[4].id);
    assert!(!ui.screen().is_watching());
    click(&mut ui);
    assert!(ui.screen().is_watching());
}
