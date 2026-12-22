//! A view as indented text, for tests and for reading a screen without one.

use std::fmt::Write;

use rndr_core::{Items, Justify, Size};
use rndr_ui::controls::ButtonVariant;
use rndr_ui::UiColor;

use crate::element::{Element, Stack};
use crate::style::Style;
use crate::tree::{Content, View};

impl<Action> View<Action> {
    /// One line per node: its name or key, what it is, and every prop that
    /// differs from the default. The format may gain props over time.
    pub fn outline(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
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
                flag(out, "on_change", f.on_change.is_some());
                flag(out, "on_submit", f.on_submit.is_some());
            }
            Element::Checkbox(c) => {
                put(out, format_args!("Checkbox {:?}", c.label));
                flag(out, "checked", c.checked);
                flag(out, "disabled", !c.enabled);
                flag(out, "on_change", c.on_change.is_some());
            }
        }
        out.push('\n');
        for slot in self.element.slots().unwrap_or_default() {
            let indent = "  ".repeat(depth + 1);
            put(out, format_args!("{indent}{}:", slot.name));
            match &slot.content {
                Content::One(view) => {
                    out.push(' ');
                    view.write(out, depth + 1);
                }
                Content::Rows(rows) => {
                    out.push('\n');
                    for (key, view) in &rows.list {
                        put(out, format_args!("{indent}  [{key}] "));
                        view.write(out, depth + 2);
                    }
                }
            }
        }
    }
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
