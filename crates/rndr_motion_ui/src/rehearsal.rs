//! Playing a game from code, without a window.

use std::path::Path;
use std::sync::Arc;

use rndr_core::{children_of, Label, TextEngine};
use rndr_kit::Harness;
use rndr_motion::{Play, Scene3d, Viewport};
use rndr_render::{Exporter, ParleyText};

use crate::input::Scripted;
use crate::{Player, PlayerAct};

/// How large the pictures are.
const SIZE: (f32, f32) = (1280.0, 800.0);

/// A [`Player`] that is played from code, without a window or a sound. Time only goes by
/// in [`wait`](Self::wait), at 62 pictures a second, so a test is the same each time.
///
/// Players are numbered from 0. What they do has the names from
/// [`Player::action`], such as `"right"`, `"jump"` or `"punch"`.
pub struct Rehearsal {
    ui: Harness<Player>,
    exporter: Option<Exporter>,
}

impl Player {
    /// Play it from code, to test it and to take pictures of it.
    pub fn rehearse(self) -> Rehearsal {
        self.harness(true)
    }

    /// Drive keyboard events instead of named script commands in a test harness.
    pub fn rehearse_keys(self) -> Rehearsal {
        self.harness(false)
    }

    fn harness(self, script: bool) -> Rehearsal {
        let viewport = Viewport::new(self.shown());
        let mut ui = Harness::build(self, SIZE, |world| {
            let fonts: Arc<dyn TextEngine> = Arc::new(ParleyText::bundled());
            world.insert_resource(fonts);
            if script {
                world.insert_local(Scripted::default());
            }
        });
        crate::add_viewport(ui.app(), viewport);
        Self::install(ui.app());
        ui.frame();
        Rehearsal { ui, exporter: None }
    }
}

impl Rehearsal {
    /// Test-only event source, not OS keyboard evidence.
    pub fn keyboard(&mut self) -> &mut Harness<Player> {
        &mut self.ui
    }

    /// Deliver a simulated window transition through the normal input system.
    pub fn window_event(&mut self, focused: bool) {
        use rndr_core::WindowFocus::*;
        rndr_core::send(
            self.ui.app().world_mut(),
            if focused { Focused } else { Blurred },
        );
        self.ui.frame();
    }

    /// Have a player press something, and let go of it again.
    pub fn press(&mut self, player: usize, action: &str) {
        if let Some(scripted) = self.ui.app().world_mut().local_mut::<Scripted>() {
            scripted.pressed.push((action.into(), player));
        }
        self.ui.frame();
    }

    /// Have a player hold something down, until [`let_go`](Self::let_go).
    pub fn hold(&mut self, player: usize, action: &str) {
        if let Some(scripted) = self.ui.app().world_mut().local_mut::<Scripted>() {
            let new = (action.to_owned(), player);
            scripted.pressed.push(new.clone());
            scripted.held.push(new);
        }
    }

    /// Have a player let go of all they hold down.
    pub fn let_go(&mut self, player: usize) {
        if let Some(scripted) = self.ui.app().world_mut().local_mut::<Scripted>() {
            scripted.held.retain(|(_, by)| *by != player);
        }
    }

    /// Let time go by.
    pub fn wait(&mut self, seconds: f32) {
        self.ui.wait((seconds.max(0.0) * 1000.0) as u64);
    }

    /// Answer the question that is shown, with the number of the answer from 0.
    pub fn choose(&mut self, answer: usize) {
        self.act(PlayerAct::Choose(answer));
    }

    /// Press **Play again** or **Next level**, once the game is won or lost.
    pub fn again(&mut self) {
        self.act(PlayerAct::Again);
    }

    fn act(&mut self, act: PlayerAct) {
        let world = self.ui.app().world_mut();
        rndr_kit::update(world, |player: &mut Player| player.act(act));
        self.ui.wait(50);
    }

    /// The game as it is now.
    ///
    /// # Panics
    ///
    /// When it can't be played, and then says why.
    pub fn game(&self) -> &Play {
        match self.ui.screen().game() {
            Ok(play) => play,
            Err(why) => panic!("the game can't be played: {why}"),
        }
    }

    /// Snapshot of the published [`Scene3d`] after [`Player::on_scene`] composition hooks.
    pub fn scene(&self) -> Scene3d {
        self.ui
            .screen()
            .shown()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Change the game as a rule would, to try something without playing up to there.
    pub fn change<T>(&mut self, does: impl FnOnce(&mut Play) -> T) -> Option<T> {
        let world = self.ui.app().world_mut();
        rndr_kit::update(world, |player: &mut Player| player.game_mut().map(does)).flatten()
    }

    /// All words on screen.
    pub fn words(&mut self) -> Vec<String> {
        let texts = rndr_paint::frame(self.ui.app()).texts();
        let mut words: Vec<String> = texts.into_iter().map(|text| text.text).collect();
        // Each is painted twice, as it has a shadow.
        words.dedup();
        let player = self.ui.screen();
        for given in player.hud_words() {
            // A look can have it in capitals.
            let painted = given.to_uppercase();
            for word in words.iter_mut().filter(|word| **word == painted) {
                *word = given.to_owned();
            }
        }
        let world = self.ui.app().world();
        let mut next = Vec::from_iter(rndr_kit::entity::<Player>(world, "hud"));
        while let Some(entity) = next.pop() {
            words.extend(
                world
                    .get::<Label>(entity)
                    .map(|label| label.text.to_string()),
            );
            next.extend(children_of(world, entity).into_iter().rev());
        }
        words.retain(|word| !word.is_empty());
        words
    }

    /// Save what is on screen as a `.png` file. This needs a graphics card, or a driver
    /// that does without, and says so when there is none.
    pub fn picture(&mut self, file: impl AsRef<Path>) -> Result<(), String> {
        let exporter = match &mut self.exporter {
            Some(exporter) => exporter,
            none => none.insert(Exporter::new().map_err(|e| e.to_string())?),
        };
        let frame = rndr_paint::frame(self.ui.app());
        let world = Some(self.ui.app().world());
        let [width, height] = [SIZE.0 as u32, SIZE.1 as u32];
        let picture = exporter.render_frame(world, &frame, width, height, 1.0);
        let picture = picture.map_err(|e| e.to_string())?;
        let png = rndr_render::encode_png(&picture);
        let png = png.map_err(|e| e.to_string())?;
        std::fs::write(file, png).map_err(|e| e.to_string())
    }
}
