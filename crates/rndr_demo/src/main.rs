//! The cinema, and a way to take films out of it. See `--help`.

use std::error::Error;
use std::path::{Path, PathBuf};

use rndr_demo::{film, shell, still, Cinema, Cut, Title, PROGRAMME};

const USAGE: &str = "\
usage: rndr_demo [FILM] [--still FILE.png | --video FILE.mp4] [--from S] [--to S]
                 [--size WIDExHIGH] [--fps N]

  (nothing)          open the cinema
  FILM               open it with that film playing
  --still FILE.png   draw one picture instead, the best one or the one at --from
  --video FILE.mp4   write the film with its music instead. This needs ffmpeg

The cinema can be driven without a window too: --tree, --script, --snap.
";

enum Take {
    Still(PathBuf),
    Video(PathBuf),
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}\n\n{USAGE}\nfilms:");
        for (id, line) in PROGRAMME.iter().map(|title| (title.id, title.line)) {
            eprintln!("  {id:<14} {line}");
        }
        std::process::exit(2);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut chosen: Option<usize> = None;
    let mut take = None;
    let mut size = [1920, 1080];
    let (mut from, mut to, mut fps) = (None, None, 30);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("`{arg}` needs a value"));
        match arg.as_str() {
            "--still" => take = Some(Take::Still(value()?.into())),
            "--video" => take = Some(Take::Video(value()?.into())),
            "--from" => from = Some(value()?.parse::<f32>()?),
            "--to" => to = Some(value()?.parse::<f32>()?),
            "--fps" => fps = value()?.parse::<u32>()?.max(1),
            "--size" => size = pixels(&value()?)?,
            // These are for the window's own headless run.
            "--script" | "--snap" => drop(value()?),
            other if other.starts_with('-') => {}
            name => {
                let found = PROGRAMME.iter().position(|title| title.id == name);
                chosen = Some(found.ok_or(format!("there is no film `{name}`"))?);
            }
        }
    }
    let title: &'static Title = &PROGRAMME[chosen.unwrap_or(0)];
    match take {
        Some(Take::Still(path)) => {
            write(&path, &still(title, from.unwrap_or(title.best), size)?)?;
        }
        Some(Take::Video(path)) => {
            let from = from.unwrap_or(0.0);
            film(
                title,
                Cut {
                    size,
                    fps,
                    from,
                    to,
                },
                &path,
            )?;
        }
        None => {
            let cinema = Cinema::new(chosen.unwrap_or(0));
            let cinema = if chosen.is_some() {
                cinema.watching()
            } else {
                cinema
            };
            shell(cinema).run();
        }
    }
    Ok(())
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| format!("can't write `{}`: {e}", path.display()))
}

/// Reads `1920x1080`.
fn pixels(text: &str) -> Result<[u32; 2], String> {
    let sides = text.split_once('x').and_then(|(wide, high)| {
        let size = [wide.parse().ok()?, high.parse().ok()?];
        size.iter().all(|side| *side > 0).then_some(size)
    });
    sides.ok_or(format!("`{text}` isn't a size such as 1920x1080"))
}
