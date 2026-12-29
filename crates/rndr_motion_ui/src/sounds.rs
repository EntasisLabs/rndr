//! What a game sounds like: the usual sounds, and files in place of them.

use std::path::Path;
use std::sync::Arc;

use rndr_kit::{view, View};
use rndr_motion::{Edit, Moment, PlayEvent, Sound, SoundTrack};

use crate::editor::{Act, Editor, Field};
use crate::style;

/// Each moment with a sound, in the order that people meet them.
const MOMENTS: [(&str, Moment); 19] = [
    ("Music", Moment::Music),
    ("Step", Moment::On(PlayEvent::Stepped)),
    ("Jump", Moment::On(PlayEvent::Jumped)),
    ("Landing", Moment::On(PlayEvent::Landed)),
    ("Coin", Moment::On(PlayEvent::Coin)),
    ("Checkpoint", Moment::On(PlayEvent::Checkpoint)),
    ("Door opens", Moment::On(PlayEvent::Door)),
    ("Hammer swings", Moment::On(PlayEvent::Swung)),
    ("Crate bumps", Moment::On(PlayEvent::Bumped)),
    ("Enemy sees you", Moment::On(PlayEvent::Noticed)),
    ("Punch", Moment::On(PlayEvent::Punched)),
    ("Punch hits", Moment::On(PlayEvent::Struck)),
    ("Enemy beaten", Moment::On(PlayEvent::Beaten)),
    ("Getting hurt", Moment::On(PlayEvent::Hurt)),
    ("Losing health", Moment::On(PlayEvent::Hit)),
    ("Hit is blocked", Moment::On(PlayEvent::Blocked)),
    ("Getting up again", Moment::On(PlayEvent::Revived)),
    ("Winning", Moment::On(PlayEvent::Won)),
    ("Losing", Moment::On(PlayEvent::Lost)),
];

impl Editor {
    /// Have the game sound like the `.wav`, `.mp3` or `.m4a` file at `path` at a
    /// moment. The status line says when that can't be done.
    pub fn set_sound_of(&mut self, moment: Moment, path: &Path) {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let name: String = name.chars().take(80).collect();
        let read = std::fs::read(path).map_err(|e| e.to_string());
        let set = read.and_then(Sound::read).and_then(|sound| {
            // Music is for in the background.
            let volume = if moment == Moment::Music { 0.5 } else { 1.0 };
            let track = SoundTrack::whole(name.clone(), Arc::new(sound), volume);
            let edit = Edit::SetSoundOf(moment, Some(track));
            self.project.edit(edit).map_err(|e| e.to_string())
        });
        self.status = match set {
            Ok(()) => String::new(),
            Err(error) => format!("Can't use {name}: {error}"),
        };
    }

    pub(crate) fn hear(&mut self, moment: Moment) {
        let own = self.project.document().sound_of(moment);
        self.voice.hear(moment, own);
    }

    /// How loud the file for a moment is, in percent.
    pub(crate) fn loudness_of(&self, moment: Moment) -> Option<f32> {
        let track = self.document().sound_of(moment)?;
        Some(track.cue().volume * 100.0)
    }

    pub(crate) fn read_loudness(&self, moment: Moment, text: &str) -> Option<Edit> {
        let volume = text.trim_end_matches('%').trim().parse::<f32>().ok()? / 100.0;
        let track = self.document().sound_of(moment)?;
        let track = SoundTrack::whole(track.name(), Arc::clone(track.sound()), volume);
        Some(Edit::SetSoundOf(moment, Some(track)))
    }

    #[view]
    pub(crate) fn sounds(&self) -> View<Act> {
        Column {
            gap: style::PANEL,
            title: Text("Sounds of the game", role = Label),
            note: Text(
                "Choose a WAV, MP3 or M4A file to use it in place of the usual sound. Music plays again and again.",
                role = Caption,
            ),
            moment: for (name, moment) in MOMENTS {
                Column {
                    key: name,
                    gap: style::SMALL,
                    head: Row {
                        gap: style::SMALL,
                        align: Center,
                        justify: SpaceBetween,
                        name: Text(name, role = Label),
                        does: Row {
                            width: Hug,
                            hear: if moment != Moment::Music || self.loudness_of(moment).is_some() {
                                Button("Hear", variant = Quiet, on_press = HearSoundOf(moment))
                            },
                            choose: Button("Choose", variant = Quiet, on_press = ChooseSoundOf(moment)),
                        },
                    },
                    own: if let Some(track) = self.document().sound_of(moment) {
                        Column {
                            gap: style::SMALL,
                            file: Text(track.name(), role = Caption),
                            set: Row {
                                gap: style::SMALL,
                                align: Center,
                                label: Text("Volume %", role = Caption),
                                volume: TextField(
                                    "{name} volume",
                                    value = self.text(Field::SoundOf(moment)),
                                    width = 64,
                                    on_change = Type(Field::SoundOf(moment)),
                                    on_submit = Submit(Field::SoundOf(moment)),
                                ),
                                usual: Button("Remove", variant = Quiet, on_press = UsualSoundOf(moment)),
                            },
                        }
                    },
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rndr_core::{send, FileChosen};
    use rndr_kit::Harness;

    use super::*;
    use crate::playback::tests::{wav, Tape};
    use crate::playback::Voice;

    #[test]
    fn a_file_is_chosen_heard_made_quieter_and_taken_out() {
        let folder = std::env::temp_dir().join(format!("rndr-sounds-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("Ding.wav");
        std::fs::write(&path, wav(1.0, &[0.2])).unwrap();
        let mut ui = Harness::build(Editor::default(), (1240.0, 1400.0), |_| {});
        crate::install(ui.app());
        let tape = Tape::new(Duration::ZERO);
        rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| {
            e.voice = Voice::new(Box::new(tape.clone()));
        });
        ui.frame();
        let coin = Moment::On(PlayEvent::Coin);
        ui.press("middle/scene/objects/all/Sounds/pick").unwrap();
        let row = "middle/inspector/sounds/moment/Coin";
        // The usual one, before anything is chosen.
        ui.press(&format!("{row}/head/does/hear")).unwrap();
        tape.run(Duration::from_millis(100), 1.0);
        assert!(tape.is_playing());
        ui.press(&format!("{row}/head/does/choose")).unwrap();
        assert!(!tape.is_playing());
        let chosen = FileChosen {
            path: Some(path.clone()),
        };
        send(ui.app().world_mut(), chosen);
        ui.frame();
        ui.frame();
        assert_eq!(
            ui.screen().document().sound_of(coin).unwrap().name(),
            "Ding"
        );
        assert!(ui.screen().document().sound().is_none());

        ui.press(&format!("{row}/head/does/hear")).unwrap();
        let before = tape.clicks().len();
        tape.run(Duration::from_millis(500), 1.0);
        assert_eq!(tape.clicks().len(), before + 1);

        let set = |ui: &mut Harness<Editor>, text: &str| {
            let field = Field::SoundOf(coin);
            let text = text.to_owned();
            rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| {
                e.act(Act::Type(field, text.clone()));
                e.act(Act::Submit(field, text));
            });
        };
        set(&mut ui, "40");
        assert_eq!(ui.screen().loudness_of(coin), Some(40.0));
        set(&mut ui, "900");
        assert_eq!(ui.screen().loudness_of(coin), Some(40.0));
        rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| {
            e.act(Act::UsualSoundOf(coin));
        });
        assert!(ui.screen().document().sound_of(coin).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn every_moment_is_there_once() {
        // The end of a talk is heard already.
        for event in PlayEvent::ALL
            .into_iter()
            .filter(|e| *e != PlayEvent::Talked)
        {
            let all = MOMENTS.iter();
            let count = all.filter(|(_, m)| *m == Moment::On(event)).count();
            assert_eq!(count, 1, "{event:?}");
        }
    }
}
