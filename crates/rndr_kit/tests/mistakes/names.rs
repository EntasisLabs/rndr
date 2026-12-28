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
        b: Button("Save", colour = Save), //~ `Button` has no `colour`; it has `icon`, `variant`, `enabled`, `on_press`, `tooltip`
        c: Buton("Save", on_press = Save), //~ no element `Buton`; did you mean `Button`?
        d: Text(title, style = Style { sise: 14 }), //~ `Style` has no `sise`; did you mean `size`?
        sc: Button("Save", shortcut = "Mod+S"), //~ `Button` has no `shortcut`; did you mean `keys`?
        mm: Menu { label: "m", x: MenuItem("x", on_press = Save) }, //~ `MenuItem` has no `on_press`; did you mean `on_pick`?
        a: Text("again"), //~ `a` is already used in this `Column`
        e: TextField("Name", on_change = Rename, on_change = Rename), //~ `on_change` is already set
    }
}

fn main() {}
