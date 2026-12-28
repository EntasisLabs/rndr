//! A view as indented text, for tests and for reading a screen without one.

use std::fmt::Write;

use rndr_core::{Items, Justify, Size};
use rndr_ui::controls::ButtonVariant;
use rndr_ui::UiColor;

use crate::element::{Element, Stack};
use crate::style::Style;
use crate::tree::{Content, View};

/// One node of an outline.
pub(crate) struct Line {
    /// Where it is, as [`View::find`] takes it.
    pub path: String,
    /// Nesting below the root.
    pub depth: usize,
    /// `name:`, `[key]`, or nothing for the root.
    pub label: String,
    /// What it is and its props.
    pub text: String,
}

impl<Action> View<Action> {
    /// One line per node: its name or key, what it is, and every prop that
    /// differs from the default. The format may gain props over time.
    pub fn outline(&self) -> String {
        render(&self.lines(), |_| None)
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        self.collect(&mut lines, &mut String::new(), 0, String::new());
        lines
    }

    fn collect(&self, lines: &mut Vec<Line>, path: &mut String, depth: usize, label: String) {
        let mut out = String::new();
        self.describe(&mut out);
        lines.push(Line {
            path: path.clone(),
            depth,
            label,
            text: out,
        });
        let base = path.len();
        for slot in self.element.slots().unwrap_or_default() {
            path.truncate(base);
            if base > 0 {
                path.push('/');
            }
            path.push_str(slot.name);
            match &slot.content {
                Content::One(view) => {
                    view.collect(lines, path, depth + 1, format!("{}: ", slot.name))
                }
                Content::Rows(rows) => {
                    lines.push(Line {
                        path: path.clone(),
                        depth: depth + 1,
                        label: format!("{}:", slot.name),
                        text: String::new(),
                    });
                    let list = path.len();
                    for (key, view) in &rows.list {
                        path.truncate(list);
                        path.push('/');
                        path.push_str(&key.to_string());
                        view.collect(lines, path, depth + 2, format!("[{key}] "));
                    }
                    path.truncate(list);
                }
            }
        }
        path.truncate(base);
    }

    fn describe(&self, out: &mut String) {
        match &self.element {
            Element::Column(s) => stack(out, "Column", s),
            Element::Row(s) => stack(out, "Row", s),
            Element::Text(t) => {
                put(out, format_args!("Text {:?}", t.content));
                if let Some(role) = t.role {
                    put(out, format_args!(" role={role:?}"));
                }
                style(out, &t.style);
            }
            Element::Button(b) => {
                put(out, format_args!("Button {:?}", b.label));
                if let Some(icon) = b.icon {
                    put(out, format_args!(" icon={icon:?}"));
                }
                flag(out, "only_icon", b.only_icon);
                if !b.hint.is_empty() {
                    put(out, format_args!(" hint={:?}", b.hint));
                }
                if b.variant != ButtonVariant::Secondary {
                    put(out, format_args!(" variant={:?}", b.variant));
                }
                flag(out, "disabled", !b.enabled);
                flag(out, "on_press", b.on_press.is_some());
            }
            Element::TextField(f) => {
                put(out, format_args!("TextField {:?}", f.label));
                if let Some(value) = &f.value {
                    put(out, format_args!(" value={value:?}"));
                }
                if !f.placeholder.is_empty() {
                    put(out, format_args!(" placeholder={:?}", f.placeholder));
                }
                if f.width != Size::Fill {
                    put(out, format_args!(" width={:?}", f.width));
                }
                flag(out, "on_change", f.on_change.is_some());
                flag(out, "on_submit", f.on_submit.is_some());
            }
            Element::Checkbox(c) => {
                put(out, format_args!("Checkbox {:?}", c.label));
                flag(out, "checked", c.checked);
                flag(out, "disabled", !c.enabled);
                flag(out, "on_change", c.on_change.is_some());
            }
            Element::Slider(s) => {
                put(out, format_args!("Slider {:?} value={}", s.label, s.value));
                for (name, end, usual) in [("min", s.min, 0.0), ("max", s.max, 1.0)] {
                    if end != usual {
                        put(out, format_args!(" {name}={end}"));
                    }
                }
                flag(out, "disabled", !s.enabled);
                flag(out, "on_change", s.on_change.is_some());
                flag(out, "on_release", s.on_release.is_some());
            }
            Element::Canvas(c) => {
                put(out, format_args!("Canvas {:?}", c.label));
                if let Some(effect) = c.effect {
                    put(out, format_args!(" effect={effect}"));
                }
                for (name, size) in [("width", c.width), ("height", c.height)] {
                    if size != Size::Fill {
                        put(out, format_args!(" {name}={size:?}"));
                    }
                }
                flag(out, "animated", c.animated);
                flag(out, "draw", c.draw.is_some());
                flag(out, "on_pointer", c.on_pointer.is_some());
            }
        }
    }
}

/// Lines as indented text, with `extra(path)` after each node that has one.
pub(crate) fn render(lines: &[Line], extra: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    for line in lines {
        let indent = "  ".repeat(line.depth);
        put(
            &mut out,
            format_args!("{indent}{}{}", line.label, line.text),
        );
        if !line.text.is_empty() {
            if let Some(more) = extra(&line.path) {
                put(&mut out, format_args!(" {more}"));
            }
        }
        out.push('\n');
    }
    out
}

fn stack<Action>(out: &mut String, name: &str, s: &Stack<Action>) {
    out.push_str(name);
    number(out, "gap", (s.gap != 0.0).then_some(s.gap));
    number(out, "padding", (s.padding != 0.0).then_some(s.padding));
    if s.align != Items::default() {
        put(out, format_args!(" align={:?}", s.align));
    }
    if s.justify != Justify::default() {
        put(out, format_args!(" justify={:?}", s.justify));
    }
    if !matches!(s.width, Size::Fill) {
        put(out, format_args!(" width={:?}", s.width));
    }
    if !matches!(s.height, Size::Hug) {
        put(out, format_args!(" height={:?}", s.height));
    }
    flag(out, "instant", s.instant);
    flag(out, "scroll", s.scroll);
    style(out, &s.style);
}

fn style(out: &mut String, s: &Style) {
    for (name, color) in [("fill", s.fill), ("color", s.color)] {
        match color {
            Some(UiColor::Token(token)) => put(out, format_args!(" {name}={token:?}")),
            Some(UiColor::Explicit(color)) => put(out, format_args!(" {name}={color:?}")), // design-lint: Prints the color a view already has.
            None => {}
        }
    }
    number(out, "size", s.size);
    number(out, "radius", s.radius);
    number(out, "inset", s.padding);
    number(out, "opacity", s.opacity);
}

fn number(out: &mut String, name: &str, value: Option<f32>) {
    if let Some(value) = value {
        put(out, format_args!(" {name}={value}"));
    }
}

fn flag(out: &mut String, name: &str, on: bool) {
    if on {
        put(out, format_args!(" [{name}]"));
    }
}

fn put(out: &mut String, text: std::fmt::Arguments<'_>) {
    out.write_fmt(text)
        .expect("writing to a String cannot fail");
}
