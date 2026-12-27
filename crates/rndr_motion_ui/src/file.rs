//! Reading and writing documents.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use rndr_motion::Document;

/// The document at `path`, or a new one when nothing is there yet.
pub fn read(path: &Path) -> Result<Option<Document>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Document::from_json(&text).map(Some),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// Replace the file at `path` in one step, so a crash can't leave half of it.
pub fn write(path: &Path, document: &Document) -> Result<(), String> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".saving");
    let partial = path.with_file_name(name);
    let done = fs::write(&partial, document.to_json()).and_then(|()| fs::rename(&partial, path));
    done.map_err(|error| {
        // Best effort. The error that matters is the first one.
        let _ = fs::remove_file(&partial);
        error.to_string()
    })
}

/// Write a file nobody has named yet, without touching any that exist.
pub fn write_new(folder: &Path, document: &Document) -> Result<PathBuf, String> {
    for number in 1.. {
        let path = match number {
            1 => folder.join("untitled.motion.json"),
            n => folder.join(format!("untitled-{n}.motion.json")),
        };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let done = file.write_all(document.to_json().as_bytes());
                return done.map(|()| path).map_err(|e| e.to_string());
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    unreachable!("the numbers don't run out")
}
