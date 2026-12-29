//! The studio: a place to build a game or an animation, and to play and share it.
//!
//! It starts with a few scenes to go on from. There are two ways to work on one, at the
//! top. **Build** says where things are for good, and has a library of them. Pull a
//! picture into the view to put it down there, or click it. **Animate** says where they
//! are at a moment, and has the timeline. Go to a time and move something, and it goes
//! there from where it was. **Play** tries the scene as a game, and **Share** makes a
//! game or a video of it.
//!
//! [`Editor`] is an ordinary `rndr_kit` screen over a
//! [`Project`](rndr_motion::Project). It keeps what isn't part of the
//! document: the selection, the tool, the playhead and the view.
//!
//! **HUD** is what shows over the game: bars, clocks, maps and whatever else there is on the left.
//! They are dragged to where they go, and go into line by themselves unless Ctrl or Cmd is held.
//! Such a HUD can be a file of its own, `NAME.hud.json`, that others and agents write as well.
//! [How to write one](https://github.com/EntasisLabs/rndr/blob/main/crates/rndr_motion_ui/HUDS.md)
//! says what can be in it.
//!
//! | Key | Does |
//! | --- | --- |
//! | Space | Plays or stops |
//! | G, R, S, D | Move, turn, size, draw |
//! | P | Poses a figure: pull on a hand and the arm follows |
//! | E | Erases strokes |
//! | `[` and `]` | Narrow and widen the pen |
//! | F | Looks at what is selected |
//! | T | Drops what is selected onto what is under it |
//! | N | Turns snapping on or off |
//! | K | Adds a moment: what is selected stays as it is now at this time |
//! | Left, Right | Steps a frame. Home goes to the start |
//! | Delete | Deletes the selected moment, animation or sound, or the objects |
//! | Escape | Cancels a drag, or what was typed in a field |
//! | Ctrl or Cmd with Z, Shift+Z | Undo, redo |
//! | Ctrl or Cmd with N, O, S | New scene, open, save |
//! | Ctrl or Cmd with A, D | Selects all, duplicates |
//! | Ctrl or Cmd with C, V | Copies, and pastes in the middle of the view |
//!
//! Drag a thing to slide it over the ground. Drag beside it, or a floor, to turn the
//! view, and with the right button to slide that. An arrow moves it along one way, and
//! where that lies across the thing only its tip does. Scroll to zoom. The timeline slides
//! and zooms the same way. Shortcuts wait while a text field has focus. A scene, a model
//! or a sound can be dropped on the window.
//!
//! A click takes the whole of what is attached together, and the next click a part of
//! it. Shift and a click selects another one too, or not any more, and Shift and a drag
//! draws a box around what to select. Several move, turn and grow as one, about their
//! middle. The dot in the middle of the handles moves over the ground, or grows all of a
//! thing evenly, as the other handles do for a thing with parts. The arrow in the list
//! shows those.
//!
//! In the timeline each thing that does something has a row, with a diamond for each
//! moment. Drag that to another time, and all that belongs to it goes along. It can go
//! on from there **Smooth**, **Steady** or with a **Jump**. **Details** has a row each
//! for position, turn and size. **Spin**, **Bounce**, **Slide** and **Pulse** are ready
//! made, of moments like any others.
//!
//! **Duplicate** puts a copy right beside. Once that has been moved, the next one goes
//! as far again, which makes rows and stairs. Pulling an arrow with Alt pulls off a
//! copy. **Snap** has things go in steps of the size next to it, and turn by 15
//! degrees. Holding Ctrl or Cmd is the other way round.
//!
//! **Level** in the library has the parts of one: a [`Piece`] is made of ordinary
//! objects, and a click puts it where the view looks, or as near as there is room. They
//! fit the size of the
//! character that is there first, which gets up the stairs and onto a platform.
//! Moving the rail of a **Mover** moves all of it.
//!
//! **Make a person**, in the library under **People**, has sliders for a body and a face, hair,
//! and clothes that fit whoever wears them. **Edit by hand** goes on with their bones, a brush for
//! which bone moves what, and what each part is made of. **Change this character** opens the same
//! for any character in the scene, who goes on with their animations in the new clothes.
//!
//! **Make a shape**, in the library under **Shapes**, has a board to draw an outline on,
//! and shows beside it what becomes of that. **Stand it up** and **Lay it flat** pull it
//! thick, and **Spin it round** turns half of a vase into a whole one. Corners and sides can
//! be pulled, corners and edges made round, and holes cut. **Done** puts it into the
//! scene and into the library under **My shapes**. Changing it later changes it everywhere.
//! **Save to My shapes** puts anything else there, too. Several things are one there,
//! such as the walls and the roof of a house.
//! What is there comes along to every other scene: it is in a file of its own as well,
//! see [`Editor::with_own_shapes`]. A scene has all that is used in it, for whoever gets
//! that.
//!
//! **3D print** starts something for a 3D printer. It is on the bed of one, in
//! millimetres, with Z up. **Holes** are shapes too, and are cut out of what they are put
//! on at once, for as long as they are there. **Things** has a few to change, such as a
//! cup. The button at the top says whether it can be printed, and shows what is wrong,
//! with a button for what can be put right. **Save to print** makes a [`PrintFile`] for the
//! program of the printer, which has it in the right size, and the colours in a 3MF.
//! Models from a file and drawings aren't printed.
//!
//! **3D model** starts something to model, one step after the other. **Push** pulls a side
//! out or pushes it in. **Bevel** takes the edge off where it is dragged, round or flat.
//! **Sketch** draws on a side, and what is drawn is cut in or stands out. A **Body** goes
//! through several cross-sections in one smooth skin, such as the shell of a car, and
//! **Mirror it** has one half make the other. The inspector lists the steps, and each can
//! still be changed or taken out later, with what came after it done again. What is
//! modeled can be copied into a game, or saved to **My shapes**, and anything
//! can be modeled further in there too.
//!
//! Under **More**, an object can be attached to another, and then it moves and turns with it. It
//! turns about its joint. **Figure** adds a person made that way, and **Pose**
//! bends its limbs. A planted foot stays where it is while the rest moves.
//!
//! A character can be made larger or smaller by typing its **Height**.
//!
//! **Add a model** gets one from a `.glb` or `.fbx` file. Its bones are objects, so it is
//! posed and animated as a figure is. The animations in the file are in the
//! inspector, and adding one makes moments that can be changed like any others.
//! It is a block in the row of its character too. Drag that to move it, or an end of it to
//! trim it or have it start over. Where two of them overlap, one turns into the
//! other. What was posed by hand moves along.
//! **From a file** gets more of them, made for a character whose bones have the
//! same names, for any other person, or for a face with the same shapes.
//!
//! A character with a face that can smile or talk has a slider for each of its
//! shapes in the inspector. Pick one by its name to see its moments in the timeline.
//!
//! **Add sound** puts a song or a voice in the timeline, and in the video. It is
//! moved and trimmed as an animation is. While it plays, the picture goes by it.
//!
//! **Sky and light** has the **Sky**: day, sunset, night or space, with its colours and
//! **Fog**, which has far things fade into it. The sun is where the light comes from.
//! Picking a sky changes the light too, unless that was changed by hand. Without a
//! sky the scene is as clear as the window behind it.
//!
//! Under **Look**, an object can **Glow** in its own colour, be **See-through** and
//! **Shine**. That is for the object alone, and not for what is attached to it, but a
//! character has one look for all of it. The video has the sky and the looks too.
//!
//! A new **Player** looks the way the view does, and so does the game at first.
//! **Play** walks around in the scene as the first **Player**, or without one as what is
//! selected or comes first, with W, A, S, D or the arrows, Shift to run, Space to jump, and F or a
//! click to punch, or with a gamepad. It goes by the animations called idle, walk, run and jump, and one
//! with punch, attack or hit in its name. A **Figure** needs none, unless the timeline
//! bends its limbs. Everything in the scene is solid
//! unless its role under **In the game it is** says otherwise,
//! and what the timeline moves takes along who stands on it. What is Loose falls,
//! rolls and gets pushed around, and the timeline only says where it starts.
//! Escape stops, and the document is as it was.
//!
//! Roles make it a game. A **Coin** is taken by touching it, and the last one opens
//! every **Door**. A **Danger** costs one of three lives, and then it goes on from the
//! last **Checkpoint**, or from the start. An **Enemy**, which can be a character or
//! anything else, does what the timeline has it do, or stands about, until it sees the
//! player. Then it goes after them, and draws back before it hits, which costs a life
//! too. Two punches beat it. Each **Player** is played by someone of their own, with keys
//! or a gamepad of their own. The **Goal** wins. Without one the last coin does, and
//! without coins the last enemy. The sound on the timeline
//! plays along. Once it is won or lost, Enter plays again.
//!
//! On a gamepad the left stick goes around, and runs when it is pushed all the way.
//! The right one looks, the button at the bottom jumps, the one on the left punches,
//! and Start pauses. It can be plugged in at any time.
//!
//! What happens is heard from where it is: steps, crates, hammers, coins, punches.
//! **Sounds** lets each be heard, or swapped for a file. **Music** goes on and on at its
//! own length, while the sound on the timeline starts over with it.
//!
//! In a game, coins glow and turn and the goal glows, as long as nobody changed their
//! look. Coins sparkle when they are taken, hits throw sparks, running raises dust,
//! and there is confetti for whoever wins.
//!
//! **Make a game** makes a game that someone can play without the editor, and only
//! on the kind of computer it was made on. On a Mac that is an app, and elsewhere
//! a folder with the program and `game.motion.json`. It is a copy of this very
//! program, which starts as a [`Player`] when it finds a game with it. What to tell
//! whoever gets it shows when it is done:
//!
//! - It isn't signed by a developer known to Apple or Microsoft. A Mac that
//!   downloaded it won't open it before **Open Anyway** is pressed in System
//!   Settings, under Privacy & Security. Windows asks too, and there it is **More
//!   info** and then **Run anyway**.
//! - A game from an Apple silicon Mac doesn't run on one with an Intel processor.
//!   One from Linux needs a system that is about as new.
//!
//! A game that was exported there before is replaced, and anything else is left
//! alone.
//!
//! Without the `editor` feature there is only the [`Player`], with the [`Piece`]s and the
//! [`figure`] to build a level of. It also runs in a browser. See `examples/web-game`.
//! `rndr_game` makes a game in a few lines with them.
//!
//! Closing the window asks first when there are changes that aren't saved.
#![deny(missing_docs)]

#[cfg(feature = "editor")]
mod close;
#[cfg(feature = "editor")]
mod editor;
mod effects;
#[cfg(feature = "editor")]
mod export;
#[cfg(feature = "editor")]
mod face;
mod figure;
#[cfg(feature = "editor")]
mod file;
mod game;
mod hud;
#[cfg(feature = "editor")]
mod hud_maker;
mod input;
pub mod input_map;
#[cfg(feature = "editor")]
mod level;
#[cfg(feature = "editor")]
mod looks;
#[cfg(feature = "editor")]
mod maker;
#[cfg(feature = "editor")]
mod materials;
#[cfg(feature = "editor")]
mod modeling;
#[cfg(feature = "editor")]
mod moves;
#[cfg(feature = "editor")]
mod overlay;
#[cfg(feature = "editor")]
mod own;
#[cfg(feature = "editor")]
mod pack;
mod pad;
#[cfg(feature = "editor")]
mod palette;
#[cfg(feature = "editor")]
mod people;
#[cfg(feature = "editor")]
mod picture;
mod pieces;
mod playback;
mod player;
#[cfg(feature = "editor")]
mod printing;
#[cfg(not(target_arch = "wasm32"))]
mod rehearsal;
#[cfg(feature = "editor")]
mod screen;
#[cfg(feature = "editor")]
mod shelf;
#[cfg(feature = "editor")]
mod sounds;
mod speakers;
#[cfg(feature = "editor")]
mod starts;
mod style;
#[cfg(feature = "editor")]
mod sun;
#[cfg(feature = "editor")]
mod timeline;

#[cfg(feature = "editor")]
pub use editor::{
    Act, Channel, Editor, Extra, Field, Leave, LightNumber, Mode, Pick, VideoNumber, Work,
};
pub use figure::figure;
#[cfg(feature = "editor")]
pub use hud::look_at_hud;
pub use hud::{
    Ammo, Bag, BagItem, Board, BossBar, Chat, Clock, Combo, Compass, Count, Crosshair, Dial, Drawn,
    Goals, HeroCard, Hud, HudDesign, HudLook, HudPart, HudPicture, HudShape, HudSpot, HudText,
    HudTrouble, KeyTip, Letter, Mark, Meter, MiniMap, Moves, News, Picture, Radar, Rank, Sign,
    Slot, Title,
};
#[cfg(feature = "editor")]
pub use hud_maker::HudAct;
pub use input_map::{
    paint_prompt_hud, shape_stick, ActionBinding, ActionFrameState, InputFrame, InputMap,
    InputSource, InputTracker, LookConfig, MouseBtn, PromptHudModel, PromptOverlay, ACTION_ATTACK,
    ACTION_BLOCK, ACTION_CROUCH, ACTION_INTERACT, ACTION_JUMP, ACTION_MOVE_BACK,
    ACTION_MOVE_FORWARD, ACTION_MOVE_LEFT, ACTION_MOVE_RIGHT, ACTION_PAUSE, ACTION_SPRINT,
    ACTION_TOGGLE_PERSPECTIVE,
};
#[cfg(feature = "editor")]
pub use looks::{LookNumber, SkyColor};
#[cfg(feature = "editor")]
pub use maker::{BoardTool, MakeAct, Stencil};
#[cfg(feature = "editor")]
pub use modeling::{Part, StepAct, StepNumber};
#[cfg(feature = "editor")]
pub use moves::Motion;
pub use pad::PadButton;
#[cfg(feature = "editor")]
pub use people::{PersonAct, PersonNumber, PersonPart, PersonPicture, PersonTab};
pub use pieces::Piece;
pub use player::{Player, PlayerAct, Stage};
#[cfg(feature = "editor")]
pub use printing::{PrintFile, Ready};
#[cfg(not(target_arch = "wasm32"))]
pub use rehearsal::Rehearsal;
#[cfg(feature = "editor")]
pub use shelf::{Section, Thing};
#[cfg(feature = "editor")]
pub use starts::Start;

#[cfg(feature = "editor")]
use std::time::Duration;

#[cfg(feature = "editor")]
use editor::Wanted;
use rndr_core::App;
#[cfg(feature = "editor")]
use rndr_core::{
    frame_wake, request_file_dialog, CapturesKeys, FileChosen, FileDialog, FileDrop, FileFilter,
    Focus, HeldKeys, Input, KeyEvent, LogicalKey, Modifiers, NamedKey, Rect, Schedule, Time,
    WindowConfig, World,
};
#[cfg(feature = "editor")]
use rndr_kit::Shell;
#[cfg(feature = "editor")]
use rndr_motion::Tool;
use rndr_motion::Viewport;
use rndr_render::GpuEffects;
#[cfg(feature = "editor")]
use rndr_ui::apply_theme_bridge;
#[cfg(feature = "editor")]
use rndr_ui::{Appearance, Density, UiTheme};
#[cfg(feature = "editor")]
use shelf::Hand;

/// The effect id the 3D viewport draws at.
pub const VIEWPORT_EFFECT: u64 = 0x6d6f_7469_6f6e;

#[cfg(feature = "editor")]
/// The editor's window. Run it to open it or, from the command line, to
/// script it.
pub fn shell(editor: Editor) -> Shell<Editor> {
    let title = editor.title();
    let viewport = Viewport::new(editor.shown());
    Shell::new(editor)
        .title(title)
        .size(1240.0, 780.0)
        .appearance(rndr_kit::Appearance::Dark)
        .setup(move |app| {
            add_viewport(app, viewport);
            install(app);
        })
}

fn add_viewport(app: &mut App, viewport: Viewport) {
    let world = app.world_mut();
    if world.resource::<GpuEffects>().is_none() {
        world.insert_resource(GpuEffects::new());
    }
    if let Some(effects) = world.resource_mut::<GpuEffects>() {
        effects.insert(VIEWPORT_EFFECT, viewport);
    }
}

#[cfg(feature = "editor")]
/// The dark theme, shortcuts, playback and the question before closing, for an app that mounted an
/// [`Editor`] itself. The viewport also needs its effect registered at
/// [`VIEWPORT_EFFECT`], which [`shell`] does.
pub fn install(app: &mut App) {
    let world = app.world_mut();
    apply_theme_bridge(world, theme());
    hud::add_fonts(&*rndr_core::text_engine(world), &[]);
    world.insert_resource(HeldKeys::default());
    let wake = frame_wake(world);
    // A script has no window, and its own idea of time.
    let heard = world.resource::<WindowConfig>().is_some();
    rndr_kit::update(world, |editor: &mut Editor| {
        editor.wake = wake;
        editor.waits = !heard;
        if heard {
            editor.voice = playback::Voice::new(Box::new(speakers::Speakers));
        }
    });
    app.add_system_front(Schedule::Input, look);
    app.add_system(Schedule::Update, step);
    app.add_system(Schedule::PostUpdate, |world| {
        hud::lay_over::<Editor>(world, "stage/hud", |editor| {
            let game = editor.game.as_ref()?;
            Some((game.hud(), game.play()))
        });
    });
    close::install(app);
}

#[cfg(feature = "editor")]
fn theme() -> UiTheme {
    UiTheme {
        appearance: Appearance::Dark,
        density: Density::Compact,
        ..UiTheme::default()
    }
}

#[cfg(feature = "editor")]
/// What was pressed this frame, and where. A focused field or button takes the
/// keys it sees out of [`Input`], so this looks first.
#[derive(Default)]
struct Pressed {
    keys: Vec<KeyEvent>,
    typing: bool,
    on_control: bool,
    /// Keys and clicks are for the question about closing.
    asking: bool,
}

#[cfg(feature = "editor")]
fn look(world: &mut World) {
    let focused = world.resource::<Focus>().and_then(|f| f.entity);
    let typing = focused.is_some_and(|e| world.has::<CapturesKeys>(e));
    input::listen(world);
    hud::listen(world);
    let plays = rndr_kit::screen::<Editor>(world).is_some_and(Editor::is_in_play_mode);
    pad::listen(world, plays);
    let input = world.resource::<Input>();
    // While text is being composed, Enter and Escape are for the composition.
    let input = input.filter(|i| i.ime_preedit.is_empty() && i.ime_commit.is_empty());
    let pressed = |key: &&KeyEvent| !key.released && !key.synthetic;
    let pressed = Pressed {
        keys: input
            .map(|i| i.keys.iter().filter(pressed).cloned().collect())
            .unwrap_or_default(),
        typing,
        on_control: focused.is_some() && !typing,
        asking: close::is_asking(world),
    };
    // A click doesn't say what was held down.
    let held = input.map_or(Modifiers::new(), |i| Modifiers {
        shift: i.shift,
        ctrl: i.ctrl,
        alt: i.alt,
        super_key: i.super_key,
    });
    let hand = Hand {
        at: input.map_or([0.0; 2], |i| i.pointer.position),
        view: rndr_kit::entity::<Editor>(world, "middle/center/viewport")
            .and_then(|view| world.get::<Rect>(view).copied()),
    };
    world.insert_local(pressed);
    if let Some(editor) = rndr_kit::screen::<Editor>(world) {
        editor.shelf.hand.set(hand);
    }
    if rndr_kit::screen::<Editor>(world).is_some_and(|editor| editor.level.held != held) {
        rndr_kit::update(world, |editor: &mut Editor| editor.level.held = held);
    }
}

#[cfg(feature = "editor")]
/// Shortcuts, then playback.
fn step(world: &mut World) {
    let passed = world.resource::<Time>().map_or(Duration::ZERO, |t| t.delta);
    let pressed = world
        .local_mut::<Pressed>()
        .map(std::mem::take)
        .unwrap_or_default();
    let clicked = world
        .resource::<Input>()
        .is_some_and(|i| i.pointer.released);
    let focused = world.resource::<Focus>().and_then(|f| f.entity);
    let on_field = focused.is_some_and(|e| world.has::<CapturesKeys>(e));
    let left = pressed.keys.iter().any(|key| {
        [NamedKey::Enter, NamedKey::Escape]
            .map(LogicalKey::Named)
            .contains(&key.logical)
    });
    // Enter and Escape finish a field. A clicked button would otherwise keep
    // focus, and take the next Space.
    let finished = if on_field {
        pressed.typing && left
    } else {
        clicked
    };
    if finished && !pressed.asking && focused.is_some() {
        world.insert_resource(Focus { entity: None });
    }
    let mut acts: Vec<Act> = pressed
        .keys
        .iter()
        .filter(|_| !pressed.asking)
        .filter_map(|key| shortcut(key, pressed.typing, pressed.on_control))
        .collect();
    // A stall shouldn't skip half the animation.
    let passed = passed.min(game::LONGEST);
    game::step(world, passed, &mut acts);
    let chosen = rndr_core::events::<FileChosen>(world).iter();
    let chosen: Vec<_> = chosen.map(|file| file.path.clone()).collect();
    let dropped = rndr_core::events::<FileDrop>(world).iter();
    let dropped: Vec<_> = dropped
        .filter(|_| !pressed.asking)
        .map(|file| file.path.clone())
        .collect();
    let editor = rndr_kit::screen::<Editor>(world);
    let wanted = editor.filter(|editor| editor.choosing);
    let wanted = wanted.and_then(|editor| Some((editor, editor.wanted?)));
    let model = || FileFilter::new("3D model", ["glb", "fbx", "gltf", "vrm"]);
    let ask = |title: &str, kind| FileDialog::open().title(title).filter(kind);
    let dialog = wanted.map(|(editor, wanted)| match wanted {
        Wanted::Model => ask("Add a model", model()),
        Wanted::Animations(_) => ask("Choose a file with animations", model()),
        Wanted::Sound | Wanted::SoundOf(_) => {
            let kind = FileFilter::new("Sound", ["wav", "mp3", "m4a", "aac"]);
            ask("Add a sound", kind)
        }
        Wanted::Game => editor.game_dialog(),
        Wanted::Scene => ask("Open a scene", FileFilter::new("Scene", ["json"])),
        Wanted::Place => editor.save_dialog(),
        Wanted::Print(file) => editor.print_dialog(file),
        Wanted::Clothes => ask("Choose something to wear", model()),
        Wanted::Picture(..) => {
            let kind = FileFilter::new("Picture", ["png", "jpg", "jpeg"]);
            ask("Choose a picture", kind)
        }
        Wanted::PersonFile => editor.person_dialog(),
        Wanted::Hud => ask("Open a HUD", FileFilter::new("HUD", ["json"])),
        Wanted::HudPlace => FileDialog::save()
            .title("Save the HUD")
            .file_name(format!("My HUD{}", hud_maker::HUD)),
        Wanted::HudPicture => {
            let kind = FileFilter::new("Picture", ["png", "jpg", "jpeg", "webp"]);
            ask("Choose a picture", kind)
        }
    });
    let choosing = dialog.is_some();
    if let Some(dialog) = dialog {
        request_file_dialog(world, dialog);
    }
    if choosing || !chosen.is_empty() || !dropped.is_empty() {
        rndr_kit::update(world, |editor: &mut Editor| {
            if std::mem::take(&mut editor.choosing) {
                // The window opens it when the next frame starts.
                editor.wake.wake();
            }
            chosen
                .iter()
                .for_each(|path| editor.chosen(path.as_deref()));
            dropped.iter().for_each(|path| editor.dropped(path));
        });
    }
    let busy = rndr_kit::screen::<Editor>(world).is_some_and(|editor| {
        editor.is_playing()
            || editor.has_export_news()
            || editor.has_person_news()
            || editor.huds.is_some()
    });
    if busy || !acts.is_empty() {
        rndr_kit::update(world, |editor: &mut Editor| {
            editor.follow_export();
            // Before Play, which starts from now and not from the last frame.
            editor.advance(passed);
            editor.follow_person(passed.as_secs_f32());
            editor.follow_hud(passed.as_secs_f32());
            for act in acts {
                editor.act(act);
            }
        });
    }
}

#[cfg(feature = "editor")]
fn shortcut(key: &KeyEvent, typing: bool, on_control: bool) -> Option<Act> {
    let held = key.modifiers;
    if held.ctrl || held.super_key {
        return match key.logical {
            LogicalKey::Character('s' | 'S') => Some(Act::Save),
            LogicalKey::Character('o' | 'O') => Some(Act::Open),
            LogicalKey::Character('n' | 'N') => Some(Act::New),
            LogicalKey::Character('z' | 'Z') if !typing && held.shift => Some(Act::Redo),
            LogicalKey::Character('z' | 'Z') if !typing => Some(Act::Undo),
            // In a field these are for its text.
            LogicalKey::Character('a' | 'A') if !typing => Some(Act::SelectAll),
            LogicalKey::Character('c' | 'C') if !typing => Some(Act::Copy),
            LogicalKey::Character('v' | 'V') if !typing => Some(Act::Paste),
            LogicalKey::Character('d' | 'D') if !typing => Some(Act::Duplicate),
            _ => None,
        };
    }
    if typing && key.logical == LogicalKey::Named(NamedKey::Escape) {
        return Some(Act::Cancel);
    }
    if typing || held.alt {
        return None;
    }
    match key.logical {
        // Space and arrows belong to a control reached with the keyboard.
        LogicalKey::Named(NamedKey::Space) | LogicalKey::Character(' ') if !on_control => {
            Some(Act::Play)
        }
        LogicalKey::Named(NamedKey::ArrowLeft) if !on_control => Some(Act::Step(-1)),
        LogicalKey::Named(NamedKey::ArrowRight) if !on_control => Some(Act::Step(1)),
        LogicalKey::Named(NamedKey::Home) => Some(Act::Start),
        LogicalKey::Named(NamedKey::Delete | NamedKey::Backspace) => Some(Act::Delete),
        LogicalKey::Named(NamedKey::Escape) => Some(Act::Cancel),
        LogicalKey::Named(NamedKey::Enter) if !on_control => Some(Act::Shape(MakeAct::Finish)),
        LogicalKey::Character(c) => match c.to_ascii_lowercase() {
            'g' => Some(Act::Mode(Mode::Handles(Tool::Move))),
            'r' => Some(Act::Mode(Mode::Handles(Tool::Rotate))),
            's' => Some(Act::Mode(Mode::Handles(Tool::Scale))),
            'p' => Some(Act::Mode(Mode::Pose)),
            'd' => Some(Act::Mode(Mode::Draw)),
            'e' => Some(Act::Mode(Mode::Erase)),
            'u' => Some(Act::Mode(Mode::Push)),
            'b' => Some(Act::Mode(Mode::Bevel)),
            'c' => Some(Act::Mode(Mode::Sketch)),
            '[' => Some(Act::Widen(0.8)),
            ']' => Some(Act::Widen(1.25)),
            'f' => Some(Act::Look),
            'k' => Some(Act::KeyAll),
            't' => Some(Act::Drop),
            'n' => Some(Act::Snap),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(all(test, feature = "editor"))]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use rndr_core::{send, take_file_dialog, Wake};
    use rndr_kit::Harness;

    use super::*;

    #[derive(Default)]
    struct Woken(AtomicBool);

    impl Wake for Woken {
        fn wake(&self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    /// The window sleeps when nothing asks for a frame, and opens a dialog at the
    /// start of one.
    #[test]
    fn import_opens_its_dialog_without_waiting_for_the_pointer() {
        let mut ui = Harness::build(Editor::default(), (1240.0, 780.0), |_| {});
        install(ui.app());
        let woken = Arc::new(Woken::default());
        ui.app().set_wake(woken.clone());
        ui.frame();
        let editor = |ui: &mut Harness<Editor>, act| {
            rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| e.act(act));
        };
        woken.0.store(false, Ordering::Relaxed);
        editor(&mut ui, Act::Import);
        let mut dialog = None;
        while dialog.is_none() && woken.0.swap(false, Ordering::Relaxed) {
            dialog = take_file_dialog(ui.app().world_mut());
            if dialog.is_none() {
                ui.frame();
            }
        }
        assert!(dialog.is_some());

        // Calling it off forgets who it was for.
        rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| {
            e.wanted = Some(Wanted::Animations(e.document().objects()[0].id()));
        });
        send(ui.app().world_mut(), FileChosen { path: None });
        ui.frame();
        editor(&mut ui, Act::Import);
        let path = Some("nobody.glb".into());
        send(ui.app().world_mut(), FileChosen { path });
        ui.frame();
        ui.run("expect toolbar/message/status Can't import nobody")
            .unwrap();
    }
}
