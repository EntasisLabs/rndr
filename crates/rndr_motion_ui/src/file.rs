//! Reading and writing documents.

use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rndr_motion::Document;

use crate::export::numbered;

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
    let claim = |path: &Path| OpenOptions::new().write(true).create_new(true).open(path);
    let path = numbered(folder, "untitled", ".motion.json", claim)?;
    fs::write(&path, document.to_json()).map_err(|e| e.to_string())?;
    Ok(path)
}
