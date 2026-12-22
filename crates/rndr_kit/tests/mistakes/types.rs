//! Mistakes only the compiler can see. They still land on the line at fault.
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act {
    Clear,
    Query(String),
    Open(u32),
}
enum Other {
    Close,
}
struct Opaque;
struct Item {
    id: Opaque,
    count: u32,
}

#[view]
fn other() -> View<Other> {
    Button("Close", on_press = Close)
}

#[view]
fn types(item: &Item, items: &[Item]) -> View<Act> {
    Column {
        gap: "wide", //~ expected `f32`, found `&str`
        align: Middle, //~ named `Middle` found for enum `Items`
        a: Button("Clear", on_press = Clera), //~ there is a variant with a similar name
        b: Button("Query", on_press = Query), //~ expected `Act`, found
        c: Button("Open", on_press = Open("7")), //~ expected `u32`, found `&str`
        d: TextField("Search", on_change = Open), //~ expected function signature `fn(String) -> _`
        e: TextField("Search", on_change = Clear), //~ expected an `Fn(String)` closure, found `Act`
        f: Text(item.count), //~ put the value in a string, like `Text("{self.count}")`
        g: Text("{item.cuont}"), //~ a field with a similar name exists
        h: item.count, //~ `u32` is not an element that sends `Act`
        i: other(), //~ `View<Other>` is not an element that sends `Act`
        rows: for item in items {
            Text("row", key = item.id) //~ `Opaque` can't be a row key
        },
        j: Colum { gap: 8 }, //~ cannot find struct, variant or union type `Colum`
    }
}

fn main() {}
