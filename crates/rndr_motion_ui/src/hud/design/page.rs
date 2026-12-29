//! `HUDS.md` says all there is, and what it shows is right.
use super::{look, table, Field, HudDesign, Takes, ALL, KNOWN};

/// What `HUDS.md` says about every part.
fn all_parts() -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for (group, name) in table::Group::ALL {
        writeln!(out, "\n### {name}").unwrap();
        for about in ALL.iter().filter(|about| about.group == group) {
            writeln!(out, "\n**`{}`** {}.\n", about.key, about.told).unwrap();
            about
                .fields
                .iter()
                .for_each(|field| tell(&mut out, field, ""));
            let part = HudDesign::new_piece(about.kind).0.write().file();
            writeln!(out, "\n```json\n{}\n```", part.trim_end()).unwrap();
        }
    }
    out
}

fn tell(out: &mut String, field: &Field, before: &str) {
    use std::fmt::Write;
    let takes = match field.takes {
        Takes::Text | Takes::Long => "text".to_owned(),
        Takes::Value => "value".to_owned(),
        Takes::Number([from, to, _, usual]) => format!("{from} to {to}, or else {usual}"),
        Takes::Yes => "`true`".to_owned(),
        Takes::One(all) => all.map_quoted(),
        Takes::Sign => "sign".to_owned(),
        Takes::Color => "colour".to_owned(),
        Takes::Picture => "picture".to_owned(),
        Takes::Thing => "name in the scene".to_owned(),
        Takes::Action => "action".to_owned(),
        Takes::List(one, _) => format!("list, of a {one} each"),
    };
    let told = match field.told {
        "" => field.name,
        told => told,
    };
    writeln!(out, "{before}- `{}` ({takes}): {told}", field.key).unwrap();
    if let Takes::List(_, fields) = field.takes {
        let deeper = format!("{before}  ");
        fields.iter().for_each(|field| tell(out, field, &deeper));
    }
}

trait Quoted {
    fn map_quoted(&self) -> String;
}

impl Quoted for [&str] {
    fn map_quoted(&self) -> String {
        let all: Vec<_> = self.iter().map(|one| format!("`{one}`")).collect();
        all.join(", ")
    }
}

/// Everything that `HUDS.md` lists, each with the words around it.
fn lists() -> [(&'static str, String); 5] {
    let known: Vec<_> = KNOWN
        .iter()
        .map(|(name, told)| format!("- `{{{name}}}`: {told}"))
        .collect();
    let signs = super::super::super::Sign::NAMED.map(|(name, _)| name);
    let colors = look::TINTS.map(|tint| format!("- `{}`: {}", tint.key, tint.name));
    [
        ("parts", all_parts()),
        ("values", format!("\n{}\n", known.join("\n"))),
        ("signs", format!("\n{}\n", signs[..].map_quoted())),
        ("fonts", format!("\n{}\n", look::FONTS[..].map_quoted())),
        ("colours", format!("\n{}\n", colors.join("\n"))),
    ]
}

#[test]
fn the_page_about_huds_has_all_there_is() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/HUDS.md");
    let page = std::fs::read_to_string(file).unwrap().replace("\r\n", "\n");
    let mut new = page.clone();
    for (name, text) in lists() {
        let [from, to] = [
            format!("<!-- {name} -->\n"),
            format!("\n<!-- end of {name} -->"),
        ];
        let start = new.find(&from).unwrap() + from.len();
        let end = new.find(&to).unwrap();
        new.replace_range(start..end, &text);
    }
    if std::env::var_os("RNDR_WRITE_HUDS").is_some() {
        std::fs::write(file, new).unwrap();
    } else {
        assert!(page == new, "run this test with RNDR_WRITE_HUDS=1");
    }
}

#[test]
fn everything_the_page_about_huds_shows_can_be_read() {
    let page = include_str!("../../../HUDS.md").replace("\r\n", "\n");
    let mut whole = 0;
    for text in page.split("```json\n").skip(1) {
        let text = text.split("```").next().unwrap();
        let is_whole = text.contains("\"parts\": [");
        whole += usize::from(is_whole);
        let text = match is_whole {
            true => text.to_owned(),
            false => format!("{{\"parts\":[{text}]}}"),
        };
        if let Err(trouble) = HudDesign::from_json(&text) {
            panic!("{trouble}\n{text}");
        }
    }
    assert!(whole > 0);
}
