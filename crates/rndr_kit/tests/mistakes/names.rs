//! Names the macro knows are wrong. All of them are reported in one build.
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act {
    Save,
    Rename(String),
}

#[view]
fn names(title: &str) -> View<Act> {
    Column {
        gpa: 8, //~ `Column` has no `gpa`; did you mean `gap`?
        spacing: 8, //~ `Column` has no `spacing`; did you mean `gap`?
        algin: Center, //~ `Column` has no `algin`; did you mean `align`?
        a: Button("Save", on_click = Save), //~ `Button` has no `on_click`; did you mean `on_press`?
        b: Button("Save", colour = Save), //~ `Button` has no `colour`; it has `icon`, `only_icon`, `hint`, `variant`, `enabled`, `on_press`
        c: Buton("Save", on_press = Save), //~ no element `Buton`; did you mean `Button`?
        d: Text(title, style = Style { sise: 14 }), //~ `Style` has no `sise`; did you mean `size`?
        a: Text("again"), //~ `a` is already used in this `Column`
        e: TextField("Name", on_change = Rename, on_change = Rename), //~ `on_change` is already set
    }
}

fn main() {}
