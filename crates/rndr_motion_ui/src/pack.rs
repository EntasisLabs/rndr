//! Makes a game that runs without the editor: a copy of this program, with the
//! scene beside it. The copy finds it with [`game_of`] when it starts.
//!
//! Nothing is added to the program itself, since an Apple silicon Mac only runs one
//! that is as it was signed. What each system wants is plain files, so any system
//! can make them and check them.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use rndr_motion::{Document, ObjectId};
use serde::{Deserialize, Serialize};

use crate::export::numbered;
use crate::game::KEYS;

/// What the scene is called in an exported game.
const GAME: &str = "game.motion.json";
/// What to do with it, for whoever gets it.
const NOTE: &str = "How to play.txt";
/// The program in an app. People only see the name of the app.
const PROGRAM: &str = "game";
/// In the `Info.plist` of an app that was exported here.
const MARK: &str = "<key>RndrExportedGame</key>";
/// What systems leave in any folder.
const LITTER: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// Which way a game is packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Mac,
    Windows,
    /// And everything like it.
    Linux,
}

impl System {
    /// The one this runs on, and so the one that its copies run on.
    pub const HERE: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };

    /// What the app or the folder of a game is called.
    pub fn file_name(self, game: &str) -> String {
        match self {
            Self::Mac => format!("{game}.app"),
            Self::Windows | Self::Linux => game.into(),
        }
    }

    /// The computers that a program made here runs on.
    fn computers(self) -> &'static str {
        match (self, std::env::consts::ARCH) {
            (Self::Mac, "aarch64") => "Macs with Apple silicon",
            (Self::Mac, _) => "Macs with an Intel processor",
            (Self::Windows, "aarch64") => "Windows on Arm",
            (Self::Windows, _) => "Windows",
            (Self::Linux, _) => "Linux on the same kind of processor",
        }
    }
}

/// The file of a game. It is one that the editor opens too, and says who is played.
#[derive(Serialize)]
struct Written<'a> {
    play_as: ObjectId,
    #[serde(flatten)]
    document: &'a Document,
}

/// What [`Document::from_json`] leaves out.
#[derive(Deserialize)]
struct Extra {
    play_as: Option<ObjectId>,
}

/// The scene in the file of a game, and who is played.
pub fn read(text: &str) -> Result<(Document, Option<ObjectId>), String> {
    let document = Document::from_json(text)?;
    let extra: Extra = serde_json::from_str(text).map_err(|e| e.to_string())?;
    Ok((document, extra.play_as))
}

/// Where `program` has its game, if it is an exported one. The file can be missing.
pub fn game_of(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?;
    if let Some(app) = app_of(program) {
        return is_app(app).then(|| app.join("Contents/Resources").join(GAME));
    }
    let game = folder.join(GAME);
    (game.is_file() || folder.join(NOTE).is_file()).then_some(game)
}

/// What the game that `program` is a copy for is called. That is its name on disk,
/// so whoever renames it renames the game.
pub fn title(program: &Path) -> String {
    let named = app_of(program).unwrap_or(program);
    plain_name(named)
}

/// The app that `program` is in, as Macs have it.
fn app_of(program: &Path) -> Option<&Path> {
    let folder = program.parent().filter(|f| f.ends_with("Contents/MacOS"))?;
    folder.parent()?.parent()
}

/// The name of an app, a program or a folder, without what it ends in.
fn plain_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let end = name.len().saturating_sub(4);
    let ends = name.get(end..).unwrap_or_default().to_ascii_lowercase();
    let cut = [".app", ".exe"].contains(&&*ends);
    name[..if cut { end } else { name.len() }].trim().to_owned()
}

fn is_app(app: &Path) -> bool {
    let list = fs::read(app.join("Contents/Info.plist")).unwrap_or_default();
    String::from_utf8_lossy(&list).contains(MARK)
}

/// Whether what is at `path` was exported here, and has nothing of anyone else in it.
fn is_export(path: &Path) -> bool {
    // A link leads to somewhere else.
    if !fs::symlink_metadata(path).is_ok_and(|found| found.is_dir()) {
        return false;
    }
    let Ok(entries) = fs::read_dir(path).and_then(Iterator::collect::<io::Result<Vec<_>>>) else {
        return false;
    };
    let is_file = |entry: &fs::DirEntry| entry.file_type().is_ok_and(|kind| kind.is_file());
    let named = |entry: &fs::DirEntry, name: &str| *entry.file_name() == *name;
    let mut own: Vec<_> = entries
        .iter()
        .filter(|entry| !LITTER.iter().any(|name| named(entry, name)))
        .collect();
    if let [contents] = own[..] {
        return named(contents, "Contents") && is_app(path);
    }
    let count = own.len();
    own.retain(|entry| is_file(entry) && !named(entry, GAME) && !named(entry, NOTE));
    // The last one is the program, whatever it is called by now.
    count == 3 && own.len() == 1
}

/// Where a game goes when `chosen` was picked. An earlier export there is replaced,
/// and it is an error when there is anything else.
fn place(system: System, chosen: &Path) -> Result<PathBuf, String> {
    let name = plain_name(chosen);
    if name.is_empty() || name.starts_with('.') {
        return Err("It needs a name.".into());
    }
    if [GAME, NOTE].contains(&&*name) {
        return Err("Another file in it is called that. Choose another name.".into());
    }
    let mut to = chosen.with_file_name(system.file_name(&name));
    // Where a game is a folder, choosing it can lead into it.
    if let Some(folder) = chosen.parent().filter(|_| system != System::Mac) {
        if plain_name(folder) == name && is_export(folder) {
            to = folder.to_owned();
        }
    }
    check(&to).map(|()| to)
}

fn check(to: &Path) -> Result<(), String> {
    if fs::symlink_metadata(to).is_ok() && !is_export(to) {
        let to = to.display();
        return Err(format!(
            "There is something else at {to} already. Choose another name."
        ));
    }
    Ok(())
}

/// A game to make.
pub struct Package {
    system: System,
    program: PathBuf,
    document: Document,
    player: ObjectId,
    to: PathBuf,
}

impl Package {
    /// A game of `document` for this system, played as `player`. `chosen` is where it
    /// goes.
    pub fn new(chosen: &Path, document: Document, player: ObjectId) -> Result<Self, String> {
        let program = std::env::current_exe().ok().filter(|path| path.is_file());
        Ok(Self {
            system: System::HERE,
            program: program.ok_or(
                "This program was moved or built again since it started. Start it again first.",
            )?,
            document,
            player,
            to: place(System::HERE, chosen)?,
        })
    }

    /// Make it, and say what to know about it. When it doesn't work out, or `stop`
    /// says so, everything is as it was.
    pub fn make(&self, stop: &dyn Fn() -> bool) -> Result<String, String> {
        let around = self.to.parent().filter(|f| *f != Path::new(""));
        let around = around.unwrap_or(Path::new("."));
        let at = |error| format!("Nothing can be written in {}: {error}", around.display());
        // Beside where it goes, so that it gets there in one step.
        let work =
            Work(numbered(around, ".rndr-game", "", |path| fs::create_dir(path)).map_err(at)?);
        let made = work.0.join(self.to.file_name().unwrap_or_default());
        let signed = self.fill(&made).map_err(|e| at(e.to_string()))?;
        if stop() {
            return Err("It was cancelled.".into());
        }
        check(&self.to)?;
        let old = work.0.join("old");
        let had_one = fs::symlink_metadata(&self.to).is_ok();
        if had_one {
            fs::rename(&self.to, &old).map_err(|error| {
                let to = self.to.display();
                format!("The game at {to} can't be replaced. Is it still running? {error}")
            })?;
        }
        if let Err(error) = fs::rename(&made, &self.to) {
            // Best effort. The error that matters is the first one.
            let _ = fs::rename(&old, &self.to);
            return Err(at(error.to_string()));
        }
        Ok(format!(
            "Made {}. {}",
            self.to.display(),
            self.advice(signed)
        ))
    }

    /// Write all of it at `path`. Says whether it was signed, where that matters.
    fn fill(&self, path: &Path) -> io::Result<bool> {
        let name = plain_name(&self.to);
        let game = Written {
            play_as: self.player,
            document: &self.document,
        };
        let game = serde_json::to_vec(&game)?;
        if self.system == System::Mac {
            let contents = path.join("Contents");
            let program = contents.join("MacOS").join(PROGRAM);
            fs::create_dir_all(contents.join("MacOS"))?;
            fs::create_dir_all(contents.join("Resources"))?;
            fs::write(contents.join("Info.plist"), info(&name))?;
            fs::write(contents.join("Resources").join(GAME), game)?;
            copy_program(&self.program, &program)?;
            let signed = sign(path);
            if !signed {
                // It still has the signature that it was built with, unless signing
                // stopped half way.
                fs::remove_file(&program)?;
                copy_program(&self.program, &program)?;
            }
            return Ok(signed);
        }
        fs::create_dir(path)?;
        fs::write(path.join(GAME), game)?;
        let windows = self.system == System::Windows;
        let file = if windows {
            format!("{name}.exe")
        } else {
            name.clone()
        };
        fs::write(path.join(NOTE), note(self.system, &name, &file))?;
        copy_program(&self.program, &path.join(&file))?;
        if windows {
            hide_console(&path.join(&file))?;
        }
        Ok(true)
    }

    /// What someone who sends it to a friend has to know.
    fn advice(&self, signed: bool) -> String {
        let computers = self.system.computers();
        match self.system {
            System::Mac if signed => format!(
                "It runs on {computers}. To send it, right-click it in Finder and choose Compress. A Mac doesn't trust a downloaded app that Apple hasn't checked, so your friend opens it once, and then presses Open Anyway in System Settings, under Privacy & Security."
            ),
            System::Mac => format!(
                "It runs on {computers}, but it couldn't be signed, so another Mac will say that it is damaged. To have it signed, run xcode-select --install in Terminal, and then export again."
            ),
            System::Windows => format!(
                "It runs on {computers}. Send the whole folder, as a zip file, which your friend unpacks first. Windows may not trust it at first. Then it is More info, and Run anyway."
            ),
            System::Linux => format!(
                "It runs on {computers}, when the system is about as new as this one. Send the whole folder. {NOTE} in it says how to start it."
            ),
        }
    }
}

/// A folder to make things in, which goes away with everything in it.
struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        // Best effort.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_program(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(to, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Sign an app as a whole, without saying by whom. The signature that the program was
/// built with doesn't cover the other files, and a Mac calls a downloaded app like that
/// damaged. Only a Mac can do this.
fn sign(app: &Path) -> bool {
    let mut codesign = Command::new("/usr/bin/codesign");
    let done = codesign.args(["--force", "--sign", "-"]).arg(app).output();
    done.is_ok_and(|done| done.status.success())
}

/// Have Windows open no console with the program at `path`, which it does for one that
/// can be used from a command line. A number in the file says which it is.
fn hide_console(path: &Path) -> io::Result<()> {
    const START: u64 = 0x3c;
    const SUBSYSTEM: u64 = 24 + 68;
    const WINDOW: u16 = 2;
    const CONSOLE: u16 = 3;
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let start = u64::from(u32::from_le_bytes(bytes(&mut file, START)?));
    let known = bytes(&mut file, start)? == *b"PE\0\0"
        && bytes(&mut file, start + SUBSYSTEM)? == CONSOLE.to_le_bytes();
    if known {
        file.seek(SeekFrom::Start(start + SUBSYSTEM))?;
        file.write_all(&WINDOW.to_le_bytes())?;
    }
    Ok(())
}

fn bytes<const N: usize>(file: &mut File, at: u64) -> io::Result<[u8; N]> {
    let mut found = [0; N];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut found)?;
    Ok(found)
}

/// The `Info.plist` of an app.
fn info(name: &str) -> String {
    let shown: String = name.chars().filter(|c| !c.is_control()).collect();
    let shown = shown.replace('&', "&amp;").replace('<', "&lt;");
    // Only these can be in an identifier, so a number tells other names apart.
    let plain = name.chars().filter(char::is_ascii_alphanumeric);
    let plain: String = plain.take(40).collect();
    let number = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |sum, byte| {
        (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>{shown}</string>
	<key>CFBundleExecutable</key>
	<string>{PROGRAM}</string>
	<key>CFBundleIdentifier</key>
	<string>rndr.game.{plain}{number:016x}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{shown}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>1.0</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.games</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSPrincipalClass</key>
	<string>NSApplication</string>
	{MARK}
	<true/>
</dict>
</plist>
"#
    )
}

fn note(system: System, name: &str, file: &str) -> String {
    let start = match system {
        System::Windows => "Unpack the whole zip file first. If Windows doesn't trust the game, press More info, and then Run anyway.",
        _ => "If nothing happens, right-click it, choose Properties, and allow it to run as a program.",
    };
    let computers = system.computers();
    let keys = KEYS.replace("  ·  ", "\n");
    format!(
        "{name}\n\nOpen \"{file}\" to play. {start}\nKeep all the files together. It runs on {computers}.\n\n{keys}\nEsc to pause\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_core::Color;
    use rndr_motion::{Object, Project};

    const SYSTEMS: [System; 3] = [System::Mac, System::Windows, System::Linux];

    /// A new empty folder, gone after the test.
    fn folder(name: &str) -> Work {
        let path = std::env::temp_dir().join(format!("rndr-pack-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Work(path)
    }

    /// The start of a Windows program that has a console, or has anything else at
    /// that place.
    fn program(subsystem: u8) -> Vec<u8> {
        let mut file = vec![7; 0x200];
        file[..2].copy_from_slice(b"MZ");
        file[0x3c..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        file[0x80..0x84].copy_from_slice(b"PE\0\0");
        file[0x80 + 92..0x80 + 94].copy_from_slice(&[subsystem, 0]);
        file
    }

    /// A floor and a hero, who isn't the first of them, exported to `chosen`.
    fn package(system: System, home: &Path, chosen: &str) -> Result<Package, String> {
        let program = home.join("editor");
        fs::write(&program, self::program(3)).unwrap();
        let mut project = Project::default();
        project.add(Object::cube("Floor", Color::WHITE)).unwrap();
        let player = project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        Ok(Package {
            system,
            program,
            document: project.document().clone(),
            player,
            to: place(system, &home.join(chosen))?,
        })
    }

    fn export(system: System, home: &Path, chosen: &str) -> Result<String, String> {
        package(system, home, chosen)?.make(&|| false)
    }

    fn names(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).unwrap();
        let mut names: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn program_in(system: System, home: &Path, name: &str) -> PathBuf {
        match system {
            System::Mac => home.join(format!("{name}.app/Contents/MacOS/game")),
            System::Windows => home.join(name).join(format!("{name}.exe")),
            System::Linux => home.join(name).join(name),
        }
    }

    #[test]
    fn the_copy_finds_its_game_and_who_is_played() {
        for system in SYSTEMS {
            let home = folder(&format!("find-{system:?}"));
            // It can be sent anywhere, and be called anything.
            for name in ["Space Run", "Größe & <Mut>", "Dr. Jump", "跳", "a'b\"c"] {
                let made = export(system, &home.0, name).unwrap();
                assert!(made.contains(&*system.file_name(name)), "{made}");
                let program = program_in(system, &home.0, name);
                assert_eq!(title(&program), name);
                let game = fs::read_to_string(game_of(&program).unwrap()).unwrap();
                let (document, player) = read(&game).unwrap();
                assert_eq!(document.object(player.unwrap()).unwrap().name, "Hero");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = fs::metadata(&program).unwrap().permissions().mode();
                    assert_eq!(mode & 0o777, 0o755);
                }
            }
            assert_eq!(names(&home.0).len(), 6, "nothing is left of making them");
            // The editor itself is no game.
            assert_eq!(game_of(&home.0.join("editor")), None);
        }
    }

    #[test]
    fn a_game_without_its_file_is_still_a_game() {
        for system in SYSTEMS {
            let home = folder(&format!("lost-{system:?}"));
            export(system, &home.0, "Run").unwrap();
            let program = program_in(system, &home.0, "Run");
            fs::remove_file(game_of(&program).unwrap()).unwrap();
            assert!(!game_of(&program).unwrap().exists());
        }
    }

    #[test]
    fn an_app_has_what_a_mac_wants() {
        let home = folder("app");
        export(System::Mac, &home.0, "A & B.app").unwrap();
        let contents = home.0.join("A & B.app/Contents");
        assert_eq!(names(&contents)[..3], ["Info.plist", "MacOS", "Resources"]);
        let list = fs::read_to_string(contents.join("Info.plist")).unwrap();
        assert!(list.contains("<string>A &amp; B</string>"));
        // Two games aren't the same app because their names have no plain letters.
        assert_ne!(info("跳"), info("走").replace("走", "跳"));
        // The program has the signature it was built with, so it stays as it is.
        if !cfg!(target_os = "macos") {
            let copy = fs::read(contents.join("MacOS/game")).unwrap();
            assert_eq!(copy, program(3));
        }
    }

    #[test]
    fn windows_opens_no_console_with_a_game() {
        let home = folder("console");
        export(System::Windows, &home.0, "Run").unwrap();
        let copy = fs::read(home.0.join("Run/Run.exe")).unwrap();
        assert!(copy == program(2), "that number, and nothing else");
        // It leaves alone what it doesn't know.
        let other = home.0.join("other");
        fs::write(&other, program(9)).unwrap();
        hide_console(&other).unwrap();
        assert!(fs::read(&other).unwrap() == program(9));
    }

    #[test]
    fn only_an_earlier_export_is_replaced() {
        for system in SYSTEMS {
            let home = folder(&format!("replace-{system:?}"));
            let name = system.file_name("Run");
            let at = home.0.join(&name);
            fs::create_dir(&at).unwrap();
            fs::write(at.join("thesis.txt"), "mine").unwrap();
            let error = export(system, &home.0, "Run").unwrap_err();
            assert!(error.contains("something else"), "{error}");
            assert_eq!(names(&at), ["thesis.txt"]);
            fs::remove_dir_all(&at).unwrap();
            fs::write(&at, "a file").unwrap();
            export(system, &home.0, "Run").unwrap_err();
            fs::remove_file(&at).unwrap();

            export(system, &home.0, "Run").unwrap();
            let game = game_of(&program_in(system, &home.0, "Run")).unwrap();
            fs::write(&game, "old").unwrap();
            fs::write(at.join(".DS_Store"), "").unwrap();
            export(system, &home.0, "Run").unwrap();
            assert_ne!(fs::read(&game).unwrap(), b"old");
            assert!(!at.join(".DS_Store").exists());

            // Someone put something of theirs in it.
            fs::write(at.join("levels.txt"), "mine").unwrap();
            export(system, &home.0, "Run").unwrap_err();
            assert!(at.join("levels.txt").exists());
            assert_eq!(names(&home.0), [&*name, "editor"]);
        }
    }

    #[test]
    fn choosing_the_folder_of_a_game_can_lead_into_it() {
        let home = folder("into");
        export(System::Linux, &home.0, "Run").unwrap();
        export(System::Linux, &home.0, "Run/Run").unwrap();
        assert_eq!(names(&home.0), ["Run", "editor"]);
        assert_eq!(
            names(&home.0.join("Run")),
            ["How to play.txt", "Run", "game.motion.json"]
        );
    }

    #[test]
    fn one_that_is_called_off_or_fails_changes_nothing() {
        let home = folder("stop");
        package(System::Linux, &home.0, "Run")
            .unwrap()
            .make(&|| true)
            .unwrap_err();
        assert_eq!(names(&home.0), ["editor"]);
        export(System::Linux, &home.0, "Run").unwrap();
        let mut broken = package(System::Linux, &home.0, "Run").unwrap();
        broken.program = home.0.join("gone");
        broken.make(&|| false).unwrap_err();
        assert_eq!(names(&home.0), ["Run", "editor"]);
        assert!(is_export(&home.0.join("Run")));
        for name in ["", ".app", " .exe", ".hidden", GAME, NOTE] {
            place(System::Linux, &home.0.join("x").with_file_name(name)).unwrap_err();
        }
    }
}
