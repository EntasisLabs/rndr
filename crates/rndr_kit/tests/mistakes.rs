//! Compiles each file in `tests/mistakes` and checks its errors.
//!
//! ` //~ text` marks a line that has an error containing `text`, and can be
//! repeated. An error on any
//! other line fails the test, so mistakes can't be blamed on generated code.
//! The text is ours or the stable part of rustc's, so new compilers don't
//! break it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// `rustc` arguments that make `rndr_kit` available, wherever cargo put it.
fn link_args() -> Vec<String> {
    let output = Command::new(env!("CARGO"))
        .args(["build", "--package", "rndr_kit", "--lib", "--locked"])
        .args(["--quiet", "--message-format", "json"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "rndr_kit did not build:\n{log}");
    let mut args = Vec::new();
    let mut folders = BTreeSet::new();
    for line in String::from_utf8(output.stdout).unwrap().lines() {
        let message: Value = serde_json::from_str(line).unwrap();
        for file in message["filenames"].as_array().into_iter().flatten() {
            let file = Path::new(file.as_str().unwrap());
            folders.insert(file.parent().unwrap().to_path_buf());
            let library = file.extension().is_some_and(|e| e == "rlib");
            if library && message["target"]["name"] == "rndr_kit" {
                args.extend(["--extern".into(), format!("rndr_kit={}", file.display())]);
            }
        }
    }
    assert!(!args.is_empty(), "cargo reported no rndr_kit library");
    for folder in folders {
        args.extend(["-L".into(), format!("dependency={}", folder.display())]);
    }
    args
}

/// Each error as `(line, message)`, with labels and help joined in.
fn errors(file: &Path, link: &[String]) -> Vec<(u64, String)> {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let output = Command::new(rustc)
        .args(["--edition", "2021", "--error-format", "json"])
        .args(["--emit", "metadata", "-A", "warnings", "--out-dir"])
        .arg(env!("CARGO_TARGET_TMPDIR"))
        .args(link)
        .arg(file)
        .output()
        .expect("rustc runs");
    let mut found = Vec::new();
    for line in String::from_utf8(output.stderr).unwrap().lines() {
        let message: Value = serde_json::from_str(line).unwrap();
        let spans = message["spans"].as_array().unwrap();
        if message["level"] != "error" || message["message"].as_str().unwrap().starts_with("abort")
        {
            continue;
        }
        let primary = spans.iter().find(|s| s["is_primary"] == true);
        let at = primary.map_or(0, |s| s["line_start"].as_u64().unwrap());
        let mut text = message["message"].as_str().unwrap().to_owned();
        let children = message["children"].as_array().unwrap();
        let labels = spans.iter().map(|s| &s["label"]);
        for part in labels.chain(children.iter().map(|c| &c["message"])) {
            if let Some(part) = part.as_str() {
                text.push_str(" | ");
                text.push_str(part);
            }
        }
        found.push((at, text));
    }
    found
}

#[test]
fn mistakes_are_explained_on_the_line_that_made_them() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mistakes");
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let link = link_args();
    let mut wrong = String::new();
    for file in files {
        let name = file.file_name().unwrap().to_string_lossy();
        let source = std::fs::read_to_string(&file).unwrap();
        let mut expected: Vec<(u64, &str)> = (1..)
            .zip(source.lines())
            .flat_map(|(n, line)| line.split(" //~ ").skip(1).map(move |text| (n, text)))
            .collect();
        for (line, text) in errors(&file, &link) {
            match expected
                .iter()
                .position(|(at, want)| *at == line && text.contains(want))
            {
                Some(found) => drop(expected.remove(found)),
                None => wrong += &format!("{name}:{line}: unexpected: {text}\n"),
            }
        }
        for (line, want) in expected {
            wrong += &format!("{name}:{line}: missing: {want}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}
