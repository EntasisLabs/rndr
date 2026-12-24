//! The right names in the wrong shape.
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act {
    Save,
}

struct Item {
    id: u32,
    title: String,
}

#[view]
fn shapes(items: &[Item], busy: bool) -> View<Act> {
    Column {
        title: "Hello", //~ `title` needs an element; for text, write `title: Text("..")`
        a: Column(gap = 8), //~ `Column` takes braces: `Column { gap: 8, .. }`
        b: Button { on_press: Save }, //~ `Button` takes parentheses: `Button("label", prop = value)`
        c: Button(on_press = Save), //~ `Button` starts with its label: `Button("..")`
        d: Text("Count: ", busy), //~ `Text` has one unnamed value, its text; name this one
        e: Text("{busy"), //~ unclosed `{` in text; write `{{` for a brace
        f: Row { key: 1, x: Text("") }, //~ a `key` is only for the rows of a `for`
        g: Text("", role = if busy { Title }), //~ this `if` needs an `else` here
        rows: for item in items {
            Text(&item.title) //~ each row of a `for` needs a `key`, so it keeps its state when the list changes; add `key = item.id`
        },
        more: for item in items {
            Row { x: Text(&item.title) } //~ each row of a `for` needs a `key`, so it keeps its state when the list changes; add `key: item.id`
        },
        h: if busy {
            Text("Busy"); //~ remove this `;` so the value before it is used
        },
        i: if busy {
            for item in items { Text("", key = item.id) } //~ put this `for` in a container
        },
        j: Divider {}, //~ `Divider` has no children; write `Divider` alone or `Divider(prop = value)`
        k: Spacer(8), //~ `Spacer` takes only `prop = value`
        l: Select(options = [(1, "a")]), //~ `Select` starts with its label: `Select("..")`
        m: List { title: Text("x") }, //~ a `List` holds one keyed `for`
        n: List { row_height: 20 }, //~ a `List` needs its rows
        o: Tabs { a: Text("x") }, //~ each child of `Tabs` is a `Tab { label: .., value: .., .. }`
        p: Tab { label: "x", value: 1 }, //~ a `Tab` goes inside `Tabs { .. }`
        q: Menu { label: "x", b: Button("y") }, //~ a `Menu` holds `MenuItem(..)`, `Divider`, `Text(..)` headings and nested `Menu { .. }`
        r: MenuItem("x"), //~ a `MenuItem` goes inside `Menu { .. }` or `ContextMenu { .. }`
        s: ContextMenu { a: MenuItem("a") },
        t: ContextMenu { a: MenuItem("a") }, //~ a `Column` has one `ContextMenu`
        u: Menu { label: "m", c: ContextMenu { a: MenuItem("a") } }, //~ a `ContextMenu` goes in the container it opens on, not in a `Menu`
        v: Page { title: "x" }, //~ a `Page` goes in the `for` of `Pages { pages: for .. { Page { .. } } }`
        w: Pages { page: Page { title: "x" } }, //~ a `Pages` holds one keyed `for`
        x: Table { label: "t", a: Text("x") }, //~ a `Table` holds `TableColumn(..)`s, then its rows
        y: TableColumn("Name"), //~ a `TableColumn` goes inside `Table { .. }`
        z: Sidebar { a: Text("x") }, //~ a `Sidebar` holds `SidebarItem("..", value = ..)`s and `SidebarSection { .. }`s
        aa: SidebarItem("x"), //~ a `SidebarItem` goes inside `Sidebar { .. }` or a `SidebarSection { .. }`
        ab: SidebarSection { title: "x" }, //~ a `SidebarSection` goes inside `Sidebar { .. }`
        af: Tree { label: "t", a: Button("x") }, //~ a `Tree` holds `TreeItem("..", value = ..)`s and `TreeBranch { label: .., value: .., .. }`es, maybe under `if`, in a keyed `for` or from a function
        ag: Column { a: TreeItem("x", value = 1) }, //~ a tree's node goes inside `Tree { .. }` or a `TreeBranch { .. }`
        ae: Palette { a: Button("x") }, //~ a `Palette` holds `MenuItem(..)`, `Divider`, `Text(..)` headings and nested `Menu { .. }`
        ad: MenuBar { a: Button("x") }, //~ a `MenuBar` holds `Menu { label: "File", .. }`s
        ac: Sidebar { s: SidebarSection { t: SidebarSection { title: "x" } } }, //~ a `SidebarSection` goes directly in a `Sidebar`, not in another section
    }
}

trait Screen {
    type Action;
    fn view(&self) -> View<Self::Action>;
}
enum Edit {
    Rename { to: String },
}
impl Screen for Item {
    type Action = Edit;

    #[view]
    fn view(&self) -> View<Self::Action> {
        TextField("Name", on_change = |to| Rename { to }) //~ name the enum here, or in the return type
    }
}

#[view]
fn no_return() { //~ a `#[view]` function returns `View<YourAction>`
    Text("")
}

#[view(gap = 8)] //~ `#[view]` takes no arguments
fn arguments() -> View<Act> {
    Text("")
}

fn main() {}
