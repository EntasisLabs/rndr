//! Keyboard shortcuts: `"Mod+Shift+R"` read into rndr_core keystrokes, and
//! each tree's bindings kept in the world's [`Keymap`].

use std::collections::HashMap;

use rndr_core::{Entity, KeyBinding, Keymap, Keystroke, NamedKey, Platform, World};

/// Read `"Mod+Shift+R"`, or a chord such as `"Mod+K Mod+S"`. `Mod` is Cmd on
/// macOS and Ctrl elsewhere. Each step needs Mod, Ctrl, Alt or Cmd, unless
/// its key is F1 to F24, so a shortcut never takes a key away from typing.
pub(crate) fn parse(text: &str) -> Result<Vec<Keystroke>, String> {
    strokes(text, false)
}

/// [`parse`] for keys that are only shown, such as a `Keybind`'s, where a
/// plain `"Escape"` or `"Shift+Enter"` is fine.
pub(crate) fn read(text: &str) -> Result<Vec<Keystroke>, String> {
    strokes(text, true)
}

fn strokes(text: &str, typing: bool) -> Result<Vec<Keystroke>, String> {
    let strokes = text
        .split_whitespace()
        .map(|step| stroke(step, typing))
        .collect::<Result<Vec<_>, _>>()?;
    if strokes.is_empty() {
        return Err("no keys".into());
    }
    Ok(strokes)
}

fn stroke(text: &str, typing: bool) -> Result<Keystroke, String> {
    let parts: Vec<&str> = text.split('+').collect();
    let (key, mods) = parts
        .split_last()
        .filter(|(k, _)| !k.is_empty())
        .ok_or("no key")?;
    let lower = key.to_ascii_lowercase();
    let mut stroke = match lower.as_str() {
        "enter" | "return" => Keystroke::named(NamedKey::Enter),
        "escape" | "esc" => Keystroke::named(NamedKey::Escape),
        "tab" => Keystroke::named(NamedKey::Tab),
        "space" => Keystroke::named(NamedKey::Space),
        "backspace" => Keystroke::named(NamedKey::Backspace),
        "delete" | "del" => Keystroke::named(NamedKey::Delete),
        "up" => Keystroke::named(NamedKey::ArrowUp),
        "down" => Keystroke::named(NamedKey::ArrowDown),
        "left" => Keystroke::named(NamedKey::ArrowLeft),
        "right" => Keystroke::named(NamedKey::ArrowRight),
        "home" => Keystroke::named(NamedKey::Home),
        "end" => Keystroke::named(NamedKey::End),
        "pageup" => Keystroke::named(NamedKey::PageUp),
        "pagedown" => Keystroke::named(NamedKey::PageDown),
        f if function(f).is_some() => Keystroke::named(NamedKey::F(function(f).unwrap())),
        _ => {
            let mut chars = key.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if !c.is_whitespace() => Keystroke::character(c),
                _ => return Err(format!("no key `{key}`")),
            }
        }
    };
    for m in mods {
        stroke = match m.to_ascii_lowercase().as_str() {
            "mod" => stroke.primary(),
            "shift" => stroke.shift(),
            "ctrl" | "control" => stroke.ctrl(),
            "alt" | "option" => stroke.alt(),
            "cmd" | "super" | "meta" => stroke.super_key(),
            other => return Err(format!("`{other}` is not a modifier")),
        };
    }
    let held = stroke.primary || stroke.ctrl || stroke.alt || stroke.super_key;
    if !typing && !held && function(&lower).is_none() {
        return Err(format!(
            "`{text}` would take a key from typing; add Mod, Ctrl, Alt or Cmd"
        ));
    }
    Ok(stroke)
}

/// `stroke` written the way [`parse`] reads it, such as `"Mod+Shift+K"`.
/// `None` for a key it has no name for.
pub(crate) fn written(stroke: &Keystroke) -> Option<String> {
    use rndr_core::{LogicalKey, Trigger};
    let Trigger::Logical(key) = stroke.trigger else {
        return None;
    };
    let key = match key {
        // A `+` would read as a separator.
        LogicalKey::Character('+') => return None,
        LogicalKey::Character(c) if !c.is_whitespace() => c.to_uppercase().to_string(),
        LogicalKey::Named(named) => match named {
            NamedKey::Enter => "Enter".into(),
            NamedKey::Escape => "Escape".into(),
            NamedKey::Tab => "Tab".into(),
            NamedKey::Space => "Space".into(),
            NamedKey::Backspace => "Backspace".into(),
            NamedKey::Delete => "Delete".into(),
            NamedKey::ArrowUp => "Up".into(),
            NamedKey::ArrowDown => "Down".into(),
            NamedKey::ArrowLeft => "Left".into(),
            NamedKey::ArrowRight => "Right".into(),
            NamedKey::Home => "Home".into(),
            NamedKey::End => "End".into(),
            NamedKey::PageUp => "PageUp".into(),
            NamedKey::PageDown => "PageDown".into(),
            NamedKey::F(n) => format!("F{n}"),
            _ => return None,
        },
        _ => return None,
    };
    let mut out = String::new();
    for (held, name) in [
        (stroke.primary, "Mod"),
        (stroke.ctrl, "Ctrl"),
        (stroke.alt, "Alt"),
        (stroke.super_key, "Cmd"),
        (stroke.shift, "Shift"),
    ] {
        if held {
            out.push_str(name);
            out.push('+');
        }
    }
    out.push_str(&key);
    Some(out)
}

fn function(key: &str) -> Option<u8> {
    let n: u8 = key.strip_prefix('f')?.parse().ok()?;
    (1..=24).contains(&n).then_some(n)
}

/// How `strokes` read on `platform`: `⇧⌘R` on macOS, `Ctrl+Shift+R` elsewhere.
pub(crate) fn shown(strokes: &[Keystroke], platform: Platform) -> String {
    strokes
        .iter()
        .map(|s| s.display(platform))
        .collect::<Vec<_>>()
        .join(" ")
}

/// How `strokes` read on `platform`, as [`shown`] has them, a key at a
/// time: `["⇧", "⌘", "R"]` on macOS, `["Ctrl", "Shift", "R"]` elsewhere.
pub(crate) fn chips(strokes: &[Keystroke], platform: Platform) -> Vec<String> {
    let mut chips = Vec::new();
    for stroke in strokes {
        let shown = stroke.display(platform);
        let mut rest = shown.as_str();
        if platform.primary_is_super() {
            // The modifier glyphs lead, then the key.
            while let Some(glyph) = rest
                .chars()
                .next()
                .filter(|c| matches!(c, '\u{2303}' | '\u{2325}' | '\u{21E7}' | '\u{2318}'))
            {
                chips.push(glyph.to_string());
                rest = &rest[glyph.len_utf8()..];
            }
        } else {
            // `Ctrl+Shift+R`; a `+` key, `Ctrl++`, keeps its plus.
            while let Some((held, tail)) = rest.split_once('+').filter(|(held, tail)| {
                !tail.is_empty() && matches!(*held, "Ctrl" | "Cmd" | "Alt" | "Shift")
            }) {
                chips.push(held.to_string());
                rest = tail;
            }
        }
        chips.push(rest.to_string());
    }
    chips
}

/// One shortcut a tree wants: pressing `entity`, or picking item `item` in
/// the menu `entity` opens.
pub(crate) struct Wanted {
    pub strokes: Vec<Keystroke>,
    pub entity: Entity,
    pub item: Option<u64>,
}

/// What each kit binding in the [`Keymap`] does, by its action name.
#[derive(Default)]
pub(crate) struct Targets(pub HashMap<String, (Entity, Option<u64>)>);

/// Replace the bindings named in `old` with `wanted`, and return their names.
pub(crate) fn install(world: &mut World, old: &[String], wanted: Vec<Wanted>) -> Vec<String> {
    if old.is_empty() && wanted.is_empty() {
        return Vec::new();
    }
    if world.resource::<Keymap>().is_none() {
        world.insert_resource(Keymap::default());
    }
    let mut names = Vec::with_capacity(wanted.len());
    let mut bindings = Vec::with_capacity(wanted.len());
    let mut targets = world
        .local_mut::<Targets>()
        .map(std::mem::take)
        .unwrap_or_default();
    for name in old {
        targets.0.remove(name);
    }
    for want in wanted {
        let name = format!("rndr_kit {:?} {}", want.entity, want.item.unwrap_or(0));
        targets.0.insert(name.clone(), (want.entity, want.item));
        bindings.push(KeyBinding::new(name.clone(), want.strokes));
        names.push(name);
    }
    world.insert_local(targets);
    let keymap = world.resource_mut::<Keymap>().unwrap();
    keymap.bindings.retain(|b| !old.contains(&b.action));
    keymap.bindings.extend(bindings);
    names
}

/// The press or pick a fired binding named `name` stands for.
pub(crate) fn target(world: &World, name: &str) -> Option<(Entity, Option<u64>)> {
    world.local::<Targets>()?.0.get(name).copied()
}

#[cfg(test)]
mod tests {
    use super::{read, written};

    #[test]
    fn written_keys_read_back_the_same() {
        for keys in [
            "Mod+K",
            "Mod+Shift+K",
            "Ctrl+Alt+Delete",
            "Cmd+Up",
            "F5",
            "Shift+F12",
        ] {
            let strokes = read(keys).unwrap();
            assert_eq!(written(&strokes[0]).as_deref(), Some(keys));
        }
        let plus = rndr_core::Keystroke::character('+').primary();
        assert_eq!(written(&plus), None, "a plus would read as a separator");
    }
}
