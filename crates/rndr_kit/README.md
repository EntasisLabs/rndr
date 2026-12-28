# rndr_kit — declarative screens for rndr

A screen is a struct. `view` says what is on screen for its state. `handle`
changes the state when the user does something. Everything the user can do is
a variant of one action enum, so a click is a plain value you can match on,
store and test.

```rust
use rndr_kit::{view, Cx, UiConsumer, View};

#[derive(Default)]
struct Counter {
    count: i32,
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    Add(i32),
    Reset,
}

impl UiConsumer for Counter {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 8,
            value: Text("Count: {self.count}", role = Title),
            buttons: Row {
                gap: 4,
                add: Button("Add 5", keys = "Mod+Up", on_press = Add(5)),
                reset: if self.count != 0 {
                    Button("Reset", on_press = Reset)
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Add(by) => self.count += by,
            Act::Reset => self.count = 0,
        }
    }
}

// A view is a value: test it without a window.
let mut counter = Counter::default();
let add = counter.view().press("buttons/add").unwrap();
assert_eq!(add, Act::Add(5));
counter.handle(add, &mut Cx::new());
assert!(counter.view().press("buttons/reset").is_some());
```

`rndr_kit::run(Counter::default())` opens it in a window, and `Shell` sets the
window up first:

```rust,no_run
# use rndr_kit::{view, Cx, UiConsumer, View};
# #[derive(Default)] struct Counter;
# impl UiConsumer for Counter {
#     type Action = ();
#     #[view] fn view(&self) -> View<()> { Text("0") }
#     fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
# }
# #[cfg(feature = "desktop")] fn main() {
# use rndr_kit::{Appearance, Shell};
Shell::new(Counter::default())
    .title("Counter")
    .size(320.0, 200.0)
    .min_size(240.0, 160.0)          // the smallest the user can make it
    .appearance(Appearance::System)  // the default: light or dark as the desktop prefers
    .run();
# }
# #[cfg(not(feature = "desktop"))] fn main() {}
```

`Appearance::System` follows the desktop when it changes; `Light` and `Dark`
stay put. The kit sits on [`rndr_ui`](../rndr_ui/README.md): every element is an
`rndr_ui` widget, with its theme, focus ring, keyboard behaviour and
accessibility. Underneath, a reconciler keeps the widgets you already have and
changes only what differs between two views.

The crate is `publish = false` for now. It is built and tested in this
workspace, but not part of the release set.

## Run the examples

```sh
cargo run -p rndr_kit --example todo       # text field, list, dialog, toast with undo
cargo run -p rndr_kit --example dashboard  # a toolbar of icons, figures in cards, a callout, filters in a sheet
cargo run -p rndr_kit --example settings   # switches, slider, select, radios, progress, image
cargo run -p rndr_kit --example preferences  # settings sections, a row that pushes a page, shortcut recorders
cargo run -p rndr_kit --example filters    # a two-handle price range, a month picker and a segmented view
cargo run -p rndr_kit --example combo      # fields that filter a list as you type, in a form
cargo run -p rndr_kit --example search     # a list filtered by a search field and tags, and a find bar over a note
cargo run -p rndr_kit --example inbox      # 10,000 streamed rows, menus, a page per message
cargo run -p rndr_kit --example account    # tabs, a growing text area, a number field
cargo run -p rndr_kit --example faq        # questions in an accordion, and a note that waits in a closed section
cargo run -p rndr_kit --example departures # split-flap departures, a ticket that flips over, pages that turn or wipe in
cargo run -p rndr_kit --example signup     # a form that checks itself when it is sent
cargo run -p rndr_kit --example people     # a table the app sorts, and an inspector to edit a row
cargo run -p rndr_kit --example notes      # menus, a command palette, a sidebar beside a split
cargo run -p rndr_kit --example files      # a folder as a tree; its files in tabbed editors, with diffs
cargo run -p rndr_kit --example planner    # a date picker, and colour wells in a list
cargo run -p rndr_kit --example calendar   # a month of events, or a week hour by hour to drag them in
cargo run -p rndr_kit --example chat       # a group conversation, avatars and a composer to write in
cargo run -p rndr_kit --example viewer     # an image to zoom into and pan around
cargo run -p rndr_kit --example badges     # badges on rows, a card on hover or focus, shortcut chips
cargo run -p rndr_kit --features tokio --example ticker  # live prices over tokio::net, rolling as they change
```

Every app built on `Shell` can also run without a window:

```sh
cargo run -p rndr_kit --example todo -- --help
cargo run -p rndr_kit --example todo -- --tree              # every node, its path and its place
cargo run -p rndr_kit --example todo -- --script steps.txt  # drive it (commands below)
cargo run -p rndr_kit --example todo -- --snap todo.png     # draw it at 2x
cargo run -p rndr_kit --example todo -- --dark --snap d.png # as on a desktop that prefers dark
```

In a test, `Harness::appearance` does what `Shell::appearance` does, and
`rndr_core::publish_system_appearance` plays the desktop changing its mind.

## Writing views

`#[view]` goes on any `fn .. -> View<Action>`. The body is a tree:

- **Containers use braces.** `Column { gap: 8, title: Text("Hi") }`. A field
  is a prop when the element has one by that name, and a named child otherwise.
  The child's name is its path: `buttons/add` above.
- **Leaves use a call.** `Button("Save", on_press = Save)`. The first argument
  is the element's main text; the rest are `prop = value`.
- **`if`, `match` and `for` go where a child does.** An `if` with no `else`
  shows nothing. Every row of a `for` needs a `key`, which becomes its path
  segment (`items/7/done`) and is how the row keeps its widgets, focus and
  scroll when rows move.
- **Text is formatted in place.** `"{self.count} left"` takes any expression;
  `{{` is a brace.
- **Events name variants.** `Save` and `Open(id)` are variants of the view's
  action enum. An event that carries a value appends it, so
  `on_change = Rename(id)` sends `Rename(id, text)`.
- **Enum props drop their prefix** (`align: Center`, `role: Title`), and plain
  numbers are points.
- **Any other `Name { .. }` is your own component**, a type that implements
  `UiComponent`, so a row can be its own struct with its own `view`.

Mistakes are compile errors in your terms, at the token you got wrong:

```text
error: `TextField` has no `on_input`; did you mean `on_change`?
error: `Text` has one unnamed value, its text; name this one: `prop = value`
error: a `MenuItem` goes inside `Menu { .. }` or `ContextMenu { .. }`
```

The suggestions cover names from other toolkits too: `on_click`, `spacing`,
`disabled`, `hotkey`, `src` and others point at the kit's name for the same
thing.

## Elements

| Element | First value | Props |
| --- | --- | --- |
| `Column`, `Row`, `Scroll` | — | `gap`, `padding`, `align`, `justify`, `width`, `height`, `instant`, `style`; children |
| `Text` | text | `role` (`Title`, `Secondary`, `Caption`, …), `style` |
| `Button` | label | `icon`, `enabled`, `on_press`, `tooltip`, `keys`, `variant` |
| `TextField` | label | `value`, `placeholder`, `width`, `error`, `help`, `on_change`, `on_submit` |
| `SearchField` | label | `value`, `placeholder`, `enabled`, `on_change`, `on_submit` |
| `FindBar` | label | `query`, `placeholder`, `matches`, `current`, `on_change`, `on_next`, `on_previous`, `on_close` |
| `MultiSelect` | label | `options`, `selected`, `enabled`, `error`, `help`, `on_change` |
| `TextArea` | label | `value`, `placeholder`, `min_lines`, `max_lines`, `error`, `help`, `on_change` |
| `CodeEditor` | label | `value`, `readonly`, `gutter`, `width`, `height`, `on_change` |
| `Diff` | label | `before`, `after`, `context`, `empty` |
| `DatePicker` | label | `selected`, `today`, `marked`, `enabled`, `width`, `on_select` |
| `MonthView { .. }` | — | `label`, `month`, `selected`, `today`, `enabled`, `height`, `on_select`, `on_day`, `on_more`, `on_navigate`; holds keyed `CalendarEvent`s |
| `HourGrid { .. }` | — | `label`, `first`, `days`, `now`, `selected`, `today`, `enabled`, `height`, `on_select`, `on_slot`, `on_move`, `on_create`, `on_navigate`; holds keyed `CalendarEvent`s |
| `CalendarEvent` | title | `day`, `last`, `start`, `end`, `time`, `fixed` |
| `ColorPicker` | label | `value`, `swatches`, `on_change`, `on_commit` |
| `ColorWell` | label | `value`, `swatches`, `on_change`, `on_commit` |
| `ImageZoom` | image | `label`, `size`, `view`, `max_zoom`, `radius`, `on_change`, `on_commit` |
| `Avatar` | name | `size`, `image`, `status` |
| `Avatars { .. }` | — | `max`, `size`; holds `Avatar`s |
| `Conversation { .. }` | — | `label`, `names`, `max_width`; holds keyed `Message`s |
| `Message` | text | `own`, `sender`, `at`, `day`, `time` |
| `Inspector { .. }` | — | `label`, `object`, `empty`; holds `Group`s and properties |
| `Group { .. }` | — | `label`; holds properties |
| `TextProperty` | label | `value`, `max`, and every property's `description`, `error`, `readonly`, `enabled`, `on_commit` |
| `NumberProperty` | label | `value`, `min`, `max`, … |
| `BoolProperty` | label | `checked`, … |
| `ChoiceProperty` | label | `options`, `selected`, … |
| `Table` / `TableColumn` | — / label | `label`, `empty`, `height`, `selected`, `sort`, `on_select`, `on_activate`, `on_sort`; `TableColumn`s, then `rows: for .. { Row { key: .., column: .. } }` / `width`, `align`, `sortable` |
| `Form` | — | `submit`, `on_submit`, and what a `Column` takes, but not `instant`; children |
| `DropZone` | — | `accepts`, `on_drop`, `on_hover`, and what a `Column` takes, but not `instant`; children |
| `Checkbox`, `Switch` | label | `checked`, `enabled`, `error`, `help`, `on_change` |
| `Slider` | label | `value`, `min`, `max`, `step`, `enabled`, `show_label`, `error`, `help`, `on_change`, `on_release` |
| `NumberField` | label | `value`, `min`, `max`, `step`, `enabled`, `error`, `help`, `on_change` |
| `Canvas` | label | `draw`, `effect`, `animated`, `width`, `height`, `on_pointer` |
| `Range` | label | `low`, `high`, `min`, `max`, `step`, `enabled`, `on_change` |
| `MonthPicker` | label | `value`, `enabled`, `width`, `on_change` |
| `Select`, `Radio`, `Segmented` | label | `options`, `selected`, `enabled`, `error`, `help`, `on_change` |
| `ComboBox` | label | `options`, `selected`, `placeholder`, `enabled`, `width`, `error`, `help`, `on_change`, `on_text`, `on_submit` |
| `Progress` | label | `value` (0 to 1; leave it out for "busy") |
| `Spinner` | label | `size` |
| `ProgressRing` | label | `value`, `size` |
| `Skeleton` | — | `width`, `height` |
| `RollingNumber` | text | `role` |
| `SplitFlap` | value | `cycle`, `cells` |
| `FlipCard` | — | `flipped`, `axis` (`Horizontal`, `Vertical`); `front` and `back` children |
| `Image` | image | `width`, `height`, `radius`, `label` |
| `Badge` | text | `tone` (`Neutral`, `Accent`, `Info`, `Success`, `Warning`, `Danger`) |
| `Keybind` | keys | — |
| `HoverCard` | — | `label`, `width`; two children: the target, then the card |
| `List` | — | `label`, `empty`, `row_height`, `width`, `height`, `selected`, `on_select`, `on_activate`, `on_move`; `rows: for .. { Row { key: .., .. } }` |
| `Tabs` / `Tab` | — | `label`, `selected`, `enabled`, `on_select` / `label`, `value`, `gap`, `padding` |
| `Accordion` / `AccordionSection` | — | `single`; holds `AccordionSection`s, named or `rows: for .. { AccordionSection { key: .., .. } }` / `title`, `open`, `on_toggle`, `gap`, `padding`; children |
| `Composer` | label | `value`, `placeholder`, `enabled`, `on_change`, `on_submit` |
| `Sidebar` / `SidebarSection` | — | `title`, `width`, `selected`, `on_select` / `title`; both hold `SidebarItem`s |
| `SidebarItem` | label | `value`, `icon`, `pinned` |
| `Tree` | — | `label`, `selected`, `on_select`, `on_activate`, `on_move`; holds `TreeItem`s and `TreeBranch`es |
| `TreeBranch` | — | `label`, `value`, `icon`, `badge`, `enabled`, `open`; holds more nodes |
| `TreeItem` | label | `value`, `icon`, `badge`, `enabled` |
| `Split` | — | `ratio`, `min`, `vertical`, `label`, `on_resize`; two children |
| `Workspace` / `Document` | — | `label`, `selected`, `on_select`, `on_close`; `rows: for .. { Document { key: .., .. } }` / `label`, `icon`, `dirty`, `gap`, `padding`; children |
| `Pages` / `Page` | — | `on_back`, `transition`; `pages: for .. { Page { key: .., .. } }` / `title`, `gap`, `padding`; children |
| `Dialog` | — | `title`, `on_close`, `gap`; children |
| `Card` | — | `title`, `width`, `gap`; children |
| `Callout` | — | `tone` (`Info`, `Success`, `Warning`, `Danger`), `title`, `text`, `on_dismiss`, `gap`; children |
| `Sheet` | — | `title`, `open`, `on_close`, `edge` (`Bottom`, `Left`, `Right`), `size`, `gap`; children |
| `Toolbar` | — | `label`; holds `IconButton`s |
| `IconButton` | icon | `label`, `variant`, `enabled`, `tooltip`, `keys`, `on_press` |
| `Toast` | message | `undo`, `seconds`, `on_undo`, `on_close` |
| `Palette` | — | `keys`, `placeholder`, `menus`; holds what a `Menu` does, and lists the `MenuBar`'s items |
| `MenuBar` | — | holds `Menu`s: the native bar on macOS and Windows, a row of menus on Linux |
| `Menu` | — | `label`, `enabled`, `tooltip`; holds `MenuItem`, `Divider`, `Text` headings and nested `Menu`s |
| `ContextMenu` | — | `enabled`; goes in the container it opens on; holds what a `Menu` holds |
| `MenuItem` | label | `on_pick`, `keys`, `shortcut`, `checked`, `enabled`, `danger` |
| `Shortcut` | keys | `enabled`, `on_press` |
| `SettingsSection { .. }` | — | `title`, `detail`, `gap`; children, most often `SettingsRow`s, named or keyed |
| `SettingsRow { .. }` | — | `title`, `detail`; children: its control at the trailing edge |
| `NavigationRow` | title | `value`, `enabled`, `on_press` |
| `ShortcutRecorder` | label | `keys`, `enabled`, `on_change`, `on_clear` |
| `Divider`, `Spacer` | — | `Spacer` takes `size`; both can be written bare |

`style` takes `fill`, `color`, `size`, `radius`, `padding` and `opacity`, with
colours from the theme's tokens (`fill: Raised`, `color: Secondary`).

`List` mounts only the rows in view, so ten thousand rows cost what fifty do.
Its rows can hold anything a `Row` can, context menus included.

## Progress and loading

`Progress` is a bar and `ProgressRing` its round form for small places; both
fill as `value` goes from 0 to 1, and with no value they show the task is
busy. `Spinner` is a busy ring. `Skeleton` is a shimmering block that holds
the place of content still on its way, and `RollingNumber` is a figure whose
digits roll to each new value.

```rust,ignore
header: Row {
    title: Text("Prices", role = Title),
    busy: if self.waiting() { ProgressRing("Connecting", size = 16) },
},
rows: for (key, quote) in self.lines() {
    Row {
        key: key,
        price: if let Some(q) = quote { RollingNumber(&q.price) } else { Skeleton(width = 56) },
    }
},
```

- A ring keeps its place as it goes from busy to filling, and eases to
  each new value. Name what is running in its label for assistive tech.
- A skeleton fills its place's width unless given one, and is as tall as
  body text unless given a `height`. It isn't read out, so say what is
  loading another way, such as a ring with a label. Under reduced motion it
  stops shimmering.
- Give a rolling number its text already formatted (`"1,284"`, `"$12.40"`,
  `"98%"`): its digits roll, rightmost first, and everything else stays put.
  It shows its first value as is and rolls only on changes; its digits are
  tabular, so it doesn't change width as it counts. `role` sets its type.

## Forms

Whether a value is acceptable is the app's to decide. The kit shows the
answer: `error` on any control puts the message under it and edges the control
in the danger colour, and tells assistive tech the control is invalid, with the
message as its description. While a check box, switch, slider, radio or
segmented control has keyboard focus its focus ring shows instead of the red
edge; a text field keeps its red border while focused. A `NumberField` shows the
message in its own line, where it also says when a typed number is out of
range. `help` is shown and read the same way while there is no error. `error` takes
an `Option`; `None` means nothing is wrong. A control keeps its focus and state
as its message comes and goes.

`Form` holds the controls that are sent together. A text field's, combo
box's or segmented control's label is shown above it; the others show their own. `submit` names the primary button that goes last, and Enter in any
of the form's text fields or combo boxes also sends `on_submit`, unless the field has its own.
When a submit leaves errors in the form, focus moves to the first of them.

```rust
use rndr_kit::{view, Cx, UiConsumer, View};

#[derive(Default)]
struct Join { email: String, tried: bool, joined: bool }

#[derive(Clone)]
enum Act { Email(String), Submit }

impl Join {
    // Errors show once the form has been sent, not while it is filled in.
    fn email_error(&self) -> Option<&'static str> {
        (self.tried && !self.email.contains('@')).then_some("Enter an email address")
    }
}

impl UiConsumer for Join {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Form {
            gap: 12,
            submit: "Join",
            on_submit: Submit,
            email: TextField(
                "Email",
                value = &self.email,
                help = "Only to sign in",
                error = self.email_error(),
                on_change = Email,
            ),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Email(email) => self.email = email,
            Act::Submit => {
                self.tried = true;
                self.joined = self.email_error().is_none();
            }
        }
    }
}
```

- When errors show is up to the app. The example above waits for the first
  submit; a length limit, like the signup example's, can show at once.
- The form's button is `form/submit` in paths and scripts; its fields keep
  their names.
- A check that needs a server goes through `cx.spawn` and sets the error when
  its answer comes back. Focus moves only on a submit whose errors are in the
  view it produces.

## Choosing as you type

A `ComboBox` is a field over a list of `options`, built like a `Select`: each
option is the app's own value with a label, `selected` is the value the app
has accepted, and `on_change` sends back the value the user picked. Typing
filters the list with the command palette's matcher, so `kto` finds Kyoto;
the arrows move through the matches, and Enter or a click picks one.

```rust
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act { City(u32), Font(String) }

#[view]
fn trip(city: Option<u32>) -> View<Act> {
    Column {
        gap: 12,
        city: ComboBox(
            "City",
            options = [(1, "Lisbon"), (2, "Oslo"), (3, "Kyoto")],
            selected = city,
            placeholder = "Type to find a city",
            on_change = City,
        ),
        font: ComboBox(
            "Typeface",
            options = [("georgia", "Georgia"), ("menlo", "Menlo")],
            on_text = Font,
        ),
    }
}
# let _ = trip(None);
```

- What is typed is a draft. Escape puts the picked label back, and leaving
  the field keeps the draft without picking anything.
- A pick the app does not take goes back to the app's `selected`, as with a
  `Select`. A new `selected` from the app replaces the field's text; the
  same one again leaves the user's typing alone.
- For text that need not be an option, `on_text` hears every edit, and
  `on_submit` hears Enter while nothing in the list matches. A box with
  `on_text` and no `on_change` hears a pick as its label's text, and keeps it
  in the field.
- In a `Form` its label shows above it, `error` edges it in the danger
  colour, and Enter with the list closed sends the form.
- `width` sets the field and its list, 280 points unless given; `placeholder`
  is "Type to filter" unless given.
- In tests, `ui.choose("city", "Oslo")` picks as a user would, and
  `ui.type_text("city", "os")` types and filters. `View::choose`, `input` and
  `submit` answer without a window.

## Searching and finding

A `SearchField` is a field with a magnifier and a button that clears it. A
`FindBar` finds text in what the app shows: the app hears the query, counts
the matches, and says which is current. A `MultiSelect` picks any number of
options from a pop-up list, each option keyed by its value.

```rust
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act { Query(String), Tags(Vec<u32>), Find(String), Next, Previous, Close }

#[view]
fn recipes(query: &str, tags: &[u32], find: &str, found: usize, at: Option<usize>) -> View<Act> {
    Column {
        gap: 12,
        search: SearchField("Search recipes", value = query, placeholder = "By name", on_change = Query),
        tags: MultiSelect(
            "Tags",
            options = [(1, "Quick"), (2, "Vegetarian"), (3, "Spicy")],
            selected = tags.iter().copied(),
            on_change = Tags,
        ),
        find: FindBar(
            "Find in note",
            query = find,
            matches = found,
            current = at,
            on_change = Find,
            on_next = Next,
            on_previous = Previous,
            on_close = Close,
        ),
    }
}
# let _ = recipes("", &[], "", 0, None);
```

- A search field's `value` works as a `TextField`'s. Its clear button shows
  while there is text, and clearing sends `on_change` with empty text, as
  deleting it all would. `on_submit` hears Enter, and in a `Form` Enter sends
  the form unless the field has its own.
- A find bar's `current` counts from 0 and shows as "2 of 5"; without one it
  says "5 matches", and "No matches" once there is a query. Previous and next
  are disabled while nothing matches. Enter in the field sends `on_next` and
  Escape sends `on_close`. The bar finds nothing itself: the app searches its
  own text, a `CodeEditor`'s included. `rndr_ui`'s `source_tools::FindBar`
  searches and replaces in a source document on its own, which is not what
  the kit's bar is for.
- A multiple choice's list stays open while options are checked; the button
  shows what is picked. `on_change` sends the whole new set, in the options'
  order. Options are told apart by key, as rows are, so one that moves or is
  filtered out keeps its identity, and a set the app refuses is not shown.
- Paths: `{search}/clear`; `{find}/clear`, `{find}/previous`, `{find}/next`
  and `{find}/close`. Typing goes to the search or find path itself.
- In tests, `ui.choose("tags", "Spicy")` checks or unchecks an option as a
  user would. `View::input`, `submit`, `press`, `close` and `choose` answer
  without a window.

## Tables

A `Table`'s columns are named `TableColumn`s. Its rows are a keyed `for` of
`Row`s whose children have the column names, one cell each:

```rust
use rndr_kit::{view, Sort, View};

#[derive(Clone)]
enum Act { Sort(Sort), Select(u32) }

struct Person { id: u32, name: String, born: u32 }

#[view]
fn people(people: &[Person], sort: Sort, selected: Option<u32>) -> View<Act> {
    Table {
        label: "People",
        sort: Some(sort),
        selected: selected,
        on_sort: Act::Sort,
        on_select: Select,
        name: TableColumn("Name", width = 180, sortable = true),
        born: TableColumn("Born", width = 80, align = End, sortable = true),
        rows: for person in people {
            Row {
                key: person.id,
                name: Text(&person.name),
                born: Text("{person.born}"),
            }
        },
    }
}
```

- The app sorts. A sortable column's header sends `on_sort` with a `Sort`
  whose `column` is the column's name: ascending, or the other way when the
  table is already sorted by that column. Order the rows and pass the `Sort`
  back; the header shows an arrow.
- `selected`, `on_select` and `on_activate` speak in row keys, as a `List`'s
  do. Enter or a double click activates.
- Paths: a header is at the column's name (`table/born`), a row at its key
  (`table/rows/4`) and a cell at the column under it (`table/rows/4/born`).
- A cell can hold any element; keys in cells are refused, as in list rows.
  A cell that names no column is a problem, and a column a row leaves out
  is empty.
- A table shows up to 256 rows, all mounted; a `List` shows any number. Cells
  are top-aligned, so keep one text size across a row.

## Pages

`Pages` is a back stack. The stack itself is yours: keep the pages in a `Vec`,
push in `handle` to go forward and pop on `on_back`. Only the last page is on
screen. The ones under it stay mounted but hidden, so going back finds them as
they were: scrolled, selected and typed into, with focus back where it was.

```rust
use rndr_kit::{view, Cx, UiConsumer, View};

enum Route { Inbox, Message(u32) }

struct Mail { stack: Vec<Route> }

#[derive(Clone)]
enum Act { Open(u32), Back }

impl UiConsumer for Mail {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Pages {
            on_back: Back,
            pages: for route in &self.stack {
                match route {
                    Route::Inbox => Page {
                        key: "inbox",
                        title: "Inbox",
                        open: Button("Open 7", on_press = Open(7)),
                    },
                    Route::Message(id) => Page {
                        key: format!("message-{id}"),
                        title: "Message {id}",
                    },
                }
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Open(id) => self.stack.push(Route::Message(id)),
            Act::Back => {
                self.stack.pop();
            }
        }
    }
}
```

- Above the page are a back button, named after the page it goes back to and
  shown only when there is one, and the page's title as a heading. Cmd+[ on
  macOS and Alt+Left elsewhere press the back button.
- A page's paths are under its key: `pages/inbox/open`, and the back button is
  `back`. A covered page has no paths, so it can't be pressed or focused, and
  `--tree` shows it as `covered`.
- A pushed page slides in from the trailing edge. A popped page slides away
  over the page under it, which is back in place at once and comes forward
  from just behind. The page sliding away takes no clicks.
- `transition` picks another way in and out: `Flip` turns the page in about
  its vertical middle, `Fold` about its leading edge, `Blinds` shows it
  through slats that open across it, `Iris` opens it out from its middle in
  a circle, and `Fade` only fades. A popped page leaves the way it came,
  over the page under it, which fades back. `Slide` is the default. Under
  reduced motion turns jump and wipes are quick, and fades stay short.
- Each page's key names it: a new key is a new page, mounted fresh.

## Accordions

An `Accordion` stacks titled sections; a click on a section's header, or
Enter or Space with it focused, opens or closes the body under it.

```rust,ignore
faq: Accordion {
    single: true,
    rows: for q in &questions {
        AccordionSection {
            key: q.id,
            title: &q.question,
            open: self.open == Some(q.id),
            on_toggle: Toggle(q.id),
            answer: Text(&q.answer),
        }
    },
},
```

- Whether a section is open is the accordion's, as a switch's state is: a
  click opens or closes it and sends its `on_toggle` with whether it is now
  open. `open` says how a section starts; a new `open` opens or closes it
  again, and the same one leaves the reader's choice alone, so a screen
  that doesn't need to know can leave both out.
- With `single`, opening a section closes the others. Each section that
  closes sends its `on_toggle(false)` first, then the one opened sends
  `on_toggle(true)`, so a screen that keeps `open` from what it hears stays
  in step.
- A closed body stays mounted: a half-typed field in it is still there when
  it opens again, and keeps its state while sections come and go around
  it. A closed body can't be focused or pressed.
- A section's path names its header, which `press` toggles: `faq/ship`, or
  `faq/rows/3` in a `for`. What it holds is under it: `faq/ship/answer`.
- A section's key is its identity, so keep keys unique; a repeated one is
  reported as `IdentityConflict`. An accordion needs at least one section
  and every child to be an `AccordionSection`, or it reports `InvalidProps`.

## Writing messages

A `Composer` is a field to write a message in and a round send button, in a
capsule that grows to six lines as the draft does. Enter or the button sends
`on_submit` with the draft and empties the field; Shift+Enter starts a new
line, and a blank draft can't be sent.

```rust,ignore
draft: Composer(
    "Message",
    value = &self.draft,
    placeholder = "Write to the room",
    on_change = Draft,
    on_submit = Send,
),
```

- `value` works as a `TextField`'s does: while it matches the field, typing
  is left alone, and when it differs the field takes it. With a `value`,
  clear it in `on_submit`, or the sent draft comes back.
- A disabled composer (`enabled = false`) can't be focused, typed in or
  sent.
- Its path names the field, which takes `type` in tests and scripts:
  `type write/draft Hello`. `write/draft/send` names the send button.

## Sidebar and panes

Most desktop apps are a `Sidebar` of places down the left and a `Split` of
panes beside it. Both fill the height they are given, so put them in a row
that does.

```rust
use rndr_kit::{view, Cx, UiConsumer, View};

#[derive(Clone, Copy, PartialEq)]
enum Place { Inbox, Folder(u32), Settings }

struct Mail { place: Place, folders: Vec<u32>, share: f64 }

#[derive(Clone)]
enum Act { Go(Place), Resize(f64) }

impl UiConsumer for Mail {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Row {
            height: Fill,
            nav: Sidebar {
                title: "Mail",
                selected: self.place,
                on_select: Go,
                inbox: SidebarItem("Inbox", value = Place::Inbox, icon = Mail),
                folders: SidebarSection {
                    title: "Folders",
                    list: for &id in &self.folders {
                        SidebarItem("Folder {id}", key = id, value = Place::Folder(id), icon = Folder)
                    },
                },
                settings: SidebarItem("Settings", value = Place::Settings, icon = Settings, pinned = true),
            },
            body: Split {
                ratio: self.share,
                min: 200,
                on_resize: Resize,
                list: Text("Messages"),
                detail: Text("Nothing open"),
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Go(place) => self.place = place,
            Act::Resize(share) => self.share = share,
        }
    }
}
```

- A sidebar picks by value, like `Tabs`: each `SidebarItem` has a `value` of
  one type, and `on_select` gets the value of the row the user picked.
  Picking the selected row sends nothing.
- Rows go in the sidebar or in a `SidebarSection` under a heading, by name or
  in a keyed `for`. A `pinned` row stays at the bottom, like Settings.
  `icon` takes an `Icon` by name, such as `Folder` or `Settings`.
- A row's path is under the sidebar's: `nav/inbox`, `nav/folders/list/3`.
  `press` picks a row there, and `choose nav "Inbox"` picks one by label.
- `ratio` is the leading pane's share. The user moves the sash by dragging,
  by the arrow keys, or back to `ratio` by double-clicking it. Without
  `on_resize` the sash stays where the user leaves it until `ratio` changes;
  with it, the app hears each new share and can keep it. The share the app
  gave is not sent back.
- `min` keeps both panes at least that wide, or tall with `vertical: true`.
  A split holds exactly two children; anything else is a problem.
- A split's path names its sash, so `set body 0.3` moves it, and its panes
  are under it: `body/list`, `body/detail`.

## Trees

`Tree` is an outline the user opens and closes, such as files and folders.
Its nodes are `TreeItem`s and `TreeBranch`es, which hold more nodes. Like a
sidebar's rows, each node has a value, and `selected`, `on_select` and
`on_activate` speak in those values. Every value has the same type, the one
`selected` has; a bare `2` is an `i32`.

```rust
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act { Show(i32), Edit(i32) }

#[view]
fn files(now: i32) -> View<Act> {
    Tree {
        label: "Files",
        selected: now,
        on_select: Show,
        on_activate: Edit,
        src: TreeBranch {
            label: "src",
            value: 1,
            icon: Folder,
            open: true,
            main: TreeItem("main.rs", value = 2, icon = File),
        },
        readme: TreeItem("README.md", value = 3, badge = "new"),
    }
}
# assert!(matches!(files(2).press("src"), Some(Act::Show(1))));
```

- A click or Space selects; the arrow keys move between rows; Right and Left
  open and close branches; Enter sends `on_activate`.
- The tree remembers which branches the user opened, from one update to the
  next. A branch's `open` is how it starts, and a new `open` from the app
  opens or closes it. A branch that leaves the view forgets.
- Selecting a node from the app opens the branches it is in and scrolls to
  it, and that selection is not sent back.
- It fills the room it is given and scrolls, and builds only the rows on
  screen. A disabled node shows and can't be selected; nor can anything in a
  disabled branch.
- Nodes as deep as the data are built in a function with the builders:
  `TreeBranch::new().label(..).value(i).rows("in", kids)`, where `kids` is a
  `Rows` of more nodes. The view can then hold `root: self.node(0)`. The
  `files` example works this way.
- Paths go through branches: `press tree/src/main` clicks that row, which
  has to be showing; `key right` opens the focused branch.
- No tree in a `List` row.

## Reordering

With `on_move`, the user drags a `List`'s rows or a `Tree`'s nodes to a new
place, or moves the focused one with Alt and the arrows. The view moves
nothing itself: it sends where the row went, `handle` changes the app's data,
and the next view shows the new order. A move the app ignores springs back.

```rust,ignore
List { label: "Chores", on_move: Moved, rows: for c in &self.chores { Text(&c.name, key = c.id) } }

Act::Moved(moved) => moved.apply(&mut self.chores),
```

- A list sends a `Move<K>`, with keys of the type the handler takes, like
  `on_select`'s: `key` moved `place` (`Before` or `After`) `target`, and
  went from position `from` to `to` among the rows shown.
- `moved.apply(&mut vec)` moves by position, for a `Vec` the list shows whole
  and in order. A list that shows some of the items, filtered or sorted,
  uses `moved.apply_by_key(&mut vec, |item| item.id)`, which places it beside
  its target wherever they are. The `notes` example's list works this way.
- A tree sends a `TreeMove<T>` in its values: `value` went `Before` or
  `After` `target`, keeping the target's parent, or `Into` it, a branch, as
  its last child. It refuses a drop into a `TreeItem` or into the node's own
  branch. Alt+Up and Alt+Down move past a neighbour, Alt+Right into the
  branch above and Alt+Left out of its branch.
- A move is announced to screen readers, and a drop where nothing would
  change is refused, as is one onto another list or tree.
- In tests, `ui.drag("list/rows/3", Place::Before, "list/rows/1")` drags
  with the pointer, and fails when the drop is refused. Scripts write
  `drag PATH before|after|into PATH`. Both rows have to be on screen.

## Documents in panes

A `Workspace` holds open documents as tabs, in panes the user arranges.
Dragging a tab onto the edge of a pane splits it; onto another tab bar moves
it there; along its own bar reorders it. The sashes between panes resize
them.

```rust,ignore
Workspace {
    selected: self.front,  // Option<u32>
    on_select: Front,      // Front(u32)
    on_close: Close,       // Close(u32)
    rows: for file in &self.open {
        Document {
            key: file.id,
            label: &file.name,
            icon: File,
            dirty: file.edited,
            text: TextArea("Text", value = &file.text, on_change = Edit(file.id)),
        }
    },
}
```

- The app owns which documents are open, and the workspace owns where each
  one is. A new document opens beside the one shown, in the pane in use,
  and is shown; when the workspace starts with several, the first is shown.
- A document keeps its content, and the state in it, when it moves to
  another pane. The layout holds from one view to the next without the app
  storing it.
- `selected` and `on_select` speak in the documents' keys. A new `selected`
  is shown, in its pane; between changes the user's choice holds.
  `on_select` hears each document the user brings to the front, by its tab
  or by moving focus into its pane.
- With `on_close`, tabs have a close button, and Ctrl+W (Cmd+W on macOS) or
  Delete closes the focused one. The app hears the key and closes the
  document by leaving it out of the view, after saving it, say. Without
  `on_close`, tabs can't be closed. An emptied pane folds away.
- Alt+Left and Alt+Right move the focused tab along its bar. A document can
  also be named (`readme: Document { .. }`), keyed by its name.
- With no documents the workspace shows nothing: put a placeholder beside
  it, with `if`.
- In tests, `ui.press("docs/rows/2")` picks a tab, `ui.key("Mod+W")` closes
  the focused one, and `ui.split("docs/rows/2", Side::Right, "docs/rows/1")`
  drags one onto another's pane. Scripts write
  `drag PATH left|right|above|below PATH`.

## Code

A `CodeEditor` edits source text in a monospaced face with line numbers. A
`Diff` compares two versions of a text line by line.

```rust,ignore
Column {
    code: CodeEditor("main.rs", value = &file.text, on_change = Edit(file.id)),
    changes: if file.text != file.saved {
        Diff("Changes", before = &file.saved, after = &file.text, context = 3)
    },
}
```

- The editor keeps its own undo history (Mod+Z, Mod+Shift+Z), selection and
  scroll while the view changes around it. `on_change` hears the whole text
  after each edit, undo or redo; giving it back as `value` changes nothing.
  A new `value` replaces the text and starts the history afresh.
- `readonly` lets the text be selected and copied but not changed, and
  `gutter = false` hides the line numbers. It fills the space it is given.
- The diff shows removed lines in the danger colour and added ones in the
  success colour, each numbered as it was and as it is, with `context`
  unchanged lines (3 unless set) around each run of changes, under a
  `@@ -1,3 +1,4 @@` heading. Alt+Down and Alt+Up, with focus in it, go to
  the next and previous run. Only the lines in view are drawn, and the diff
  is worked out again only when one of its texts changes.
- The diff is Myers' algorithm. Past a thousand differences it stops
  searching and shows the rest of the middle as removed, then added.
- In tests, `ui.type_text("code", "fn")` types where the caret is, at the
  end of the text to begin with, and `ui.key("Mod+Z")` undoes. The editor
  says what changed a frame after the keys, and the harness waits for it.

## Dates and colours

A `DatePicker` is a month to choose a day from. A `ColorPicker` lays out a
saturation and brightness square, a hue strip, a hex code and any swatches;
a `ColorWell` is a dot and hex code that opens one in a popover.

```rust,ignore
Row {
    due: DatePicker("Due", selected = self.due, today = Some(today), on_select = Due),
    tint: ColorWell("Tint", value = self.tint, swatches = presets(), on_commit = Tint),
}
```

- Dates are `CalendarDate`s and colours `Color`s, both re-exported.
  `CalendarDate::new(2026, 12, 25)` is `None` for a day that doesn't exist.
- Both are controlled: the view shows a day chosen, or a colour, by giving
  back what `on_select`, `on_change` or `on_commit` heard. A day the view
  already chose isn't sent again.
- The date picker's header names the month and has buttons to the months
  either side. They only look: nothing is chosen, so the app hears nothing.
  Arrows move the chosen day, by day and week, Home and End to the ends of
  the week and Page Up and Page Down by month, and the month shown follows
  a newly chosen day. With nothing chosen it opens on `today`, or the
  month the clock says. Days in `marked` carry a dot. It is 280 points
  wide unless `width` says otherwise; `enabled = false` stops picks, but
  the months can still be looked through.
- `on_change` hears each colour change as it happens, during a drag too;
  `on_commit` hears only finished ones: a drag let go, Enter in the hex
  code, a swatch or a key. A well's popover closes with Escape or a press
  outside it.

## Ranges and months

A `Range` is a slider with two handles, for a span such as a price from
and to. A `MonthPicker` is a year's months, to pick one, as a report or
billing period would want.

```rust,ignore
Column {
    price: Range("Price", low = self.low, high = self.high, max = 500, step = 10, on_change = Price),
    month: MonthPicker("Report month", value = self.month, on_change = Month),
}
```

- `on_change` on a range hears `(low, high)` when either handle moves, so
  its action holds a pair: `Price((f64, f64))`. Both are clamped to `min`
  and `max` (0 and 100 unless set), snapped to `step` and in order: the
  handles can meet but not pass.
- Each handle is a slider of its own for the keyboard and assistive tech,
  named for the range with "start" or "end". With focus, the arrows move
  it a step, Page Up and Page Down ten, and Home and End as far as it can
  go. Their paths are `low` and `high` under the range's: `set price/low 20`.
- A month is a `CalendarDate`, as for the date picker: `on_change` hears
  the first of the month, and `value` takes any day in it. The month the
  view gave isn't sent again.
- The header names the year and has buttons to the years either side.
  They only look, and a newly given `value` shows its own year. The arrows
  move between months, a row at a time up and down. A month's path is its
  number under the picker's, and the year's buttons are `prev` and `next`:
  `press month/3`. It is 280 points wide unless `width` says otherwise;
  `enabled = false` stops picks, but the years can still be looked through.
- Both are controlled: without `on_change`, or with `enabled = false`,
  neither can change.

## Calendars

A `MonthView` is a month of events; an `HourGrid` is one to seven days
hour by hour, a week from Sunday unless `days` and `first` say otherwise.
Both hold keyed `CalendarEvent`s and sit under a header with the dates'
name, a Today button and buttons to the dates either side.

```rust,ignore
Column {
    month: MonthView {
        label: "Plans",
        selected: Some(self.day),
        today: Some(today),
        on_select: Open,
        on_day: Day,
        events: for e in &self.events {
            CalendarEvent(&e.title, key = e.id, day = e.day, start = e.start, end = e.end)
        },
    },
    week: HourGrid {
        label: "Week",
        today: Some(today),
        now: self.minutes,
        on_select: Open,
        on_slot: Slot,
        on_move: Moved,
        on_create: Create,
        events: for e in &self.events {
            CalendarEvent(&e.title, key = e.id, day = e.day, start = e.start, end = e.end)
        },
    },
}
```

- An event runs from `day` to `last`, or just `day`. With `start` and
  `end`, minutes after midnight on its first and last day, it is timed
  and reads as its start, such as "09:00", unless `time` says otherwise;
  without, it lasts all day. A row that isn't a `CalendarEvent`, or has no
  `day`, is a [problem](#when-something-cant-be-shown) and left out.
- Keys tell events apart: `on_select` hears the key of the event picked,
  and an event keeps its entity, and its focus, while others are added,
  removed or moved around it. Its path is the calendar's, the rows' name
  and its key, such as `month/events/7`.
- A month's `on_day` hears a day picked, and `on_more` the day whose
  "3 more" was. An hour grid's `on_slot` hears a `CalendarSlot`: the day
  and, when the click was among the hours, the half hour under it.
- With `on_move`, an hour grid's events can be dragged to another time
  or day, or by an edge to change their length, and it hears an
  `EventMove` with the event's key and where it would be. With
  `on_create`, a drag across empty hours sends the `CalendarSpan` asked
  for. Nothing moves until `handle` changes the events; Escape cancels a
  drag. Without `on_move`, events stay put.
- The header's buttons only look: nothing is chosen, and `on_navigate`
  hears the first day now shown, such as to load its events. The dates
  shown follow a new `month` or `first`, or a newly chosen day off the
  page shown; otherwise they stay where the buttons left them. Paths
  `month/prev`, `month/today` and `month/next` press them, and
  `month/day/9` the 9th.
- Both fill the room they are given unless `height` says otherwise.
  Every event has the accent colour: `rndr_ui`'s calendars have no colour
  per event yet.
- In tests and scripts, `date/prev`, `date/next` and `date/day/25` name the
  header buttons and the days of the month shown, `tint/swatch/0` names a
  swatch, and `well/swatch/0` a swatch in a well's popover once it is open.

## People and conversations

An `Avatar` is a person or agent as a circle with their initials, tinted by
their name so they keep one colour everywhere, with an optional photo and a
presence dot. `Avatars` overlaps several, with "+N" for the rest. A
`Conversation` shows `Message`s as bubbles.

```rust,ignore
Column {
    here: Avatars { max: 3, people: for p in &room { Avatar(&p.name, key = p.id, status = p.status) } },
    chat: Conversation {
        label: "Chat",
        names: true,
        messages: for m in &said {
            Message(&m.text, key = m.id, own = m.mine, sender = &m.who, at = m.at, day = &m.day, time = &m.time)
        },
    },
}
```

- `status` is an `AvatarStatus`: `Online`, `Away`, `Busy` or `Offline`.
  Avatars read as their name and presence ("Ada, online"); a group reads as
  "Ana, Ben and 2 others". `image` takes the same sources as `Image`, and
  the initials show until it has loaded.
- Messages go oldest first and need keys that stay with them: a message
  keeps its bubble while others arrive or older history loads above it.
- The reader's own messages sit on the right in the accent colour. Messages
  from one sender less than five minutes apart (`at` is in seconds) form a
  run with one `time` under it, and a change of `day` starts a heading.
  `names` shows who is talking above each run from someone else.
- The thread stays at the newest message until the reader scrolls up, and
  then offers a way back. It sends nothing: write with a `Composer` under
  it (see [Writing messages](#writing-messages)).
- In tests and scripts each message's path, `chat/messages/3`, names its
  bubble.

## Flip cards and split-flap displays

`FlipCard` holds a `front` and a `back` and turns over in perspective when
`flipped` changes: about its vertical middle by default, or its horizontal
middle with `axis: Vertical`.

```rust,ignore
card: FlipCard {
    flipped: self.flipped,
    front: Button("Show answer", on_press = Turn),
    back: Text("Lima"),
},
```

- It starts the way `flipped` says, without turning; a new value turns it
  over, and the same one again leaves it be.
- Only the side facing the viewer is there to use. The other side is out of
  the tab order, the accessibility tree and hit testing, and its paths
  (`card/back/..` while the front shows) press nothing. A side turning away
  takes no clicks from the moment it starts, and focus in it is let go.
- The card is as wide as it is given and as tall as the side it shows.

`SplitFlap` shows a value as on a flip clock or a departure board, each
character on its own card split across the middle.

```rust,ignore
gate: SplitFlap("GATE {self.gate}", cycle = true, cells = 8),
```

- When the value changes, the top half of each changed card folds down
  about the split, showing the new top half, and the new bottom half lands
  over the old one. Changed cards start one after another from the left.
- `cycle` rolls a card through the characters between the old one and the
  new one (a space, `A`–`Z`, then `0`–`9`, round again), at most eight of
  them. Characters off that drum go straight there.
- Every card is the same width, figures and capitals alike, and drawn from
  theme tokens. `cells` pads the value on the left with blank cards, so a
  shorter value keeps its place. A value that grows a card rolls each place
  from what it showed.
- Assistive tech reads the whole value as one label, the new value at once;
  the cards are not read one by one.
- Under reduced motion each card changes at once.
- Both turn with `Perspective`, `Backface::Hidden` and `Prop::RotateX` or
  `Prop::RotateY` from `rndr_core`. A renderer without the perspective
  composite draws the turns flat.

## Zooming into images

`ImageZoom` shows an image whole and lets the reader look closer. Drag to
pan, Ctrl/⌘ and the wheel or a pinch to zoom about the pointer, the wheel to
pan once zoomed in, and a double-click to go between the whole image and
twice as close. With focus, `+` and `-` zoom, `0` shows it whole, `1` shows
actual pixels and the arrows pan.

```rust,ignore
photo: ImageZoom(PHOTO, label = "Dunes", view = self.view, on_change = Look),
```

- Where it looks is a `ZoomPan`: `zoom` over the whole image and the
  `center` of the image, `0..=1` across, at the middle of the viewer.
  `ZoomPan::FIT` is the whole image.
- `view` moves it when it changes. Giving the same one again leaves the
  reader's own view alone, so a screen that only wants to hear moves can
  leave `view` out or keep it as it was.
- `on_change` hears every move as it happens, which suits a readout;
  `on_commit` hears finished ones (a drag let go, a wheel tick, a key),
  which suits saving.
- The kit reads the size of a PNG or JPEG from its bytes. For an `ImageId`
  or another format give `size = (width, height)` in pixels, or the viewer
  reports `InvalidProps`.
- `max_zoom` (default 8) is the closest it goes. At the whole image the
  wheel scrolls what it sits in.

## Badges, key chips and hover cards

A `Badge` is a short capsule label, a state or a count, in a `tone`. A
`Keybind` shows a shortcut as one chip per key. A `HoverCard` tells more
about what it holds, in a card that floats beside it.

```rust,ignore
Row {
    person: HoverCard {
        label: &p.name,
        who: Avatar(&p.name, status = p.status),
        card: Column {
            name: Text(&p.name, role = Heading),
            about: Text(&p.about),
        },
    },
    push: Spacer,
    state: Badge(&p.state, tone = Warning),
    keys: Keybind("Mod+Shift+D"),
}
```

- A badge reads as its text. `tone` is a `BadgeTone`, quiet `Neutral` by
  default.
- `Keybind` takes keys written as for `keys` ("Mod+K", a chord such as
  "Mod+K Mod+S") and shows them as menus and the palette do: `⇧ ⌘ D` on
  macOS, `Ctrl Shift D` elsewhere. A key alone, such as "Escape", is fine,
  since it only shows. It presses nothing; a `Shortcut` does that.
- A `HoverCard` holds two children: the target, which sits in the layout
  as it would alone, then the card's content. The card opens after the
  pointer rests on the target, or at once when the target has focus, and
  goes when both leave, on Escape or on a press elsewhere. A target that
  takes focus, such as a button, keeps it and its path; any other is made
  focusable, so the keyboard reaches the card too. The card is for reading;
  actions go on the target or in a menu.
- In tests and scripts, `point PATH` rests the pointer on `PATH` and
  `point away` takes it off; the card's content is at `person/card/..`.

## Properties

An `Inspector` shows an object's properties in groups, each edited as a
draft the user commits or cancels: the kind of panel beside a canvas or a
table.

```rust,ignore
Inspector {
    label: "Shape",
    object: shape.id,
    general: Group {
        label: "General",
        title: TextProperty("Title", value = &shape.title, max = 48, on_commit = Title),
        visible: BoolProperty("Visible", checked = shape.visible, on_commit = Visible),
    },
    width: NumberProperty("Width", value = shape.width, min = 0, max = 2000, on_commit = Width),
}
```

- Typing, toggling or picking only changes a draft. Enter (in text and
  numbers) or the property's Commit button sends it to `on_commit`; Escape,
  Cancel or leaving the property puts back the value the view gave.
  Nothing changes until the view gives the new value back.
- A number outside `min`..`max`, or text longer than `max`, can't be
  committed, and says why under it. `error` is the app's own complaint
  about the value it gave, and blocks committing until it is `None`.
- `object` names whose properties they are. When it changes, drafts left on
  the old object are dropped rather than committed to the new one.
- Properties outside any `Group` go in one named after the inspector.
  A `ChoiceProperty` sends back the app's own value, like `Select`.
- It fills the space it is given, and scrolls.
- In tests and scripts each property's path names its editor, so
  `ui.type_text("props/general/title", "x")` types into it and
  `ui.choose("props/align", "End")` picks; `…/commit` and `…/cancel` name
  its buttons.

## File drops

A `DropZone` is a column that takes files dragged in from the desktop. A drop
sends `on_drop` with the paths; with `accepts`, only those with one of its
extensions, in any case.

```rust,ignore
DropZone {
    accepts: ["png", "jpg"],
    on_drop: Add,          // Add(Vec<PathBuf>)
    on_hover: Over,        // Over(bool)
    padding: 24,
    hint: Text(if self.over { "Let go to add them" } else { "Drop images here" }),
    browse: Button("Choose…", on_press = Browse),
}
```

- While files it would take are over it, it has a dashed edge in the accent
  colour, and `on_hover` hears `true`, then `false` when they leave, are
  dropped, or the drag is called off.
- A drop goes to the smallest zone under the pointer that takes the file, so a
  zone for images can sit inside one for anything, which gets the rest. Where
  the platform gives no point, it goes to the screen's only zone, and to none
  when there are several.
- A drop needs a pointer: give the same files a way in by keyboard too, such
  as a button that asks `cx.pick_file`.
- Reading the files is the app's work: do it in `cx.spawn`. The `notes`
  example's list takes `.txt` and `.md` files this way.
- The runner reports drops on macOS, Windows and X11; not on Wayland. None of
  them has been tried on a real desktop yet.
- In tests, `ui.drop_files("zone", &["a.png"])`, `ui.hover_files(..)` and
  `ui.leave_files()` act as the platform would. Scripts write
  `drop PATH FILE ..`, `hover PATH FILE ..` and `hover off`.

## Effects

`handle` gets a `cx` for work that takes time or leaves the screen. What that
work produces comes back to `handle` as an ordinary action, on the UI thread.

| Ask | Does |
| --- | --- |
| `cx.spawn(future)` | Runs off the UI thread; its output is the next action |
| `cx.stream(\|sink\| async move { .. })` | Runs off the UI thread, sending actions in order as it goes |
| `cx.after(delay, action)` | Sends `action` once `delay` has passed |
| `.key("search")` on any of those | Replaces the pending ask with that key, whose result then never arrives |
| `cx.cancel("search")` | Drops a keyed ask |
| `cx.focus(path)` / `cx.unfocus()` | Moves keyboard focus once the new view is on screen |
| `cx.copy(text)` / `cx.paste(make)` | Writes the clipboard / sends its text back as `make(text)` |
| `cx.pick_file(dialog, make)` | Shows an open or save dialog; sends the chosen path back as `make(path)` |

`start(&mut self, cx)` runs once when the screen is mounted, for loading data.
A debounced search that never shows a stale result is two lines:

```rust
use std::time::Duration;
use rndr_kit::{view, Cx, UiConsumer, View};

#[derive(Default)]
struct Search {
    query: String,
    hits: Vec<String>,
}

#[derive(Clone)]
enum Act {
    Typed(String),
    Run,
    Found(Vec<String>),
}

impl UiConsumer for Search {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let found = self.hits.len();
        Column {
            query: TextField("Search", value = &self.query, on_change = Typed),
            hits: Text("{found} found"),
        }
    }

    fn start(&mut self, cx: &mut Cx<Self>) {
        cx.focus("query");
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        match action {
            Act::Typed(text) => {
                self.query = text;
                // Typing again within 300 ms starts the wait over and drops a
                // search that is still running.
                cx.after(Duration::from_millis(300), Act::Run).key("search");
            }
            Act::Run => {
                let query = self.query.clone();
                cx.spawn(async move { Act::Found(vec![query]) }).key("search");
            }
            Act::Found(hits) => self.hits = hits,
        }
    }
}
```

The screen owns what it asked for: mounting it again cancels all of it. A task
that panics sends nothing. On the desktop, tasks run on rndr_core's thread
pool; in the harness they run on its clock, so timing tests are exact.

### Tokio

Futures from tokio, and from the crates built on it (most HTTP clients and
database drivers, `tokio::fs`, `tokio::time`), need a tokio runtime around them.
Turn on the `tokio` feature and `cx.spawn` and `cx.stream` poll their work
inside one, so those futures and `tokio::spawn` work there:

```toml
rndr_kit = { version = "..", features = ["tokio"] }
```

```rust,ignore
Act::Load => {
    cx.spawn(async {
        let body = reqwest::get("https://example.com").await?.text().await?;
        Act::Loaded(body)
    })
    .key("load");
}
```

- The runtime is the app's own when `handle` runs inside a multi-threaded one,
  as under `#[tokio::main]`. Otherwise the kit starts one, with two workers,
  the first time it is needed. A current-thread runtime is passed over: its
  thread is running the app, so it would never drive the task's IO.
- The work is still polled on rndr's workers. Keys, `cx.cancel` and mounting
  again drop it as before, a panic sends nothing, and `rndr_core::sleep` and a
  stream's `send` keep working.
- The `ticker` example is a whole app on it: `#[tokio::main]` starts a price
  server on this machine, a `cx.stream` reads it with `tokio::net` into a
  `Table`, Disconnect is `cx.cancel`, and Ping is a `cx.spawn` under
  `tokio::time::timeout`.
- `Harness::settle` gives real time to tasks and streams that are still out, so
  tests that wait on tokio's timers or a local server settle. Tokio's timers
  run on real time; the app's clock is still the harness's.

### Open and save dialogs

`cx.pick_file` shows the platform's dialog and sends the path the user chose
back to `handle`. Cancelling sends nothing.

```rust,ignore
Act::Open => {
    let text = FileFilter::new("Text", ["txt", "md"]);
    cx.pick_file(FileDialog::open().filter(text), Act::Read);
}
Act::Export => {
    let dialog = FileDialog::save().title("Export").file_name("Note.txt");
    cx.pick_file(dialog, Act::Write);
}
Act::Read(path) => {
    cx.spawn(async move { Act::Loaded(std::fs::read_to_string(path).unwrap_or_default()) });
}
```

- The native dialogs need the `dialog` feature, which is off by default like
  rndr's own: `features = ["dialog"]`. Without it nothing shows, and only the
  harness answers.
- One dialog shows at a time. Asking again before the first is answered
  replaces it, and only the second ask gets an answer.
- The dialog is modal, so read and write the file in `cx.spawn` to keep the
  window drawing. The `notes` example's File › Open… and Export… do this.
- In tests, `Harness::choose_file(Some(path))` answers as the user would, or
  `None` cancels, and returns the dialog that was asked for. Scripts write
  `file PATH` or `file cancel`. `settle` fails at once while a dialog waits,
  saying so.

## Keyboard shortcuts

`keys = "Mod+S"` on a `Button` or `MenuItem` presses or picks it from anywhere
in the window while it is enabled; a `MenuItem` also shows them, as the
platform writes them (`⌘S` on macOS, `Ctrl+S` elsewhere). `Shortcut("Mod+K",
on_press = ..)` binds keys with no control. Steps separated by a space are a
chord: `"Mod+K Mod+F"`.

- `Mod` is Cmd on macOS and Ctrl elsewhere.
- Each step needs Mod, Ctrl, Alt or Cmd, unless it is F1–F24, so a shortcut
  never takes a key away from typing.
- When two enabled things want the same keys, the first in the view has them
  and the other is a problem (below).
- Keys inside `List` rows and `ContextMenu`s are refused, since every row would
  want them. Bind one `Shortcut` and show it with `shortcut = ".."`.

## Settings screens

A preferences screen is `SettingsSection`s of `SettingsRow`s. A row has a
title, an optional `detail` line under it, and its control at the trailing
edge: a `Switch`, a `Select`, a `Button`, a `ShortcutRecorder`, anything.

```rust,ignore
general: SettingsSection {
    title: "General",
    gap: 12,
    launch: SettingsRow {
        title: "Open at login",
        detail: "Start when you sign in.",
        control: Switch("Open at login", checked = self.launch, on_change = Launch),
    },
    privacy: NavigationRow("Privacy", value = self.shared(), on_press = Open(Screen::Privacy)),
},
shortcuts: SettingsSection {
    title: "Shortcuts",
    search: SettingsRow {
        title: "Search",
        keys: ShortcutRecorder(
            "Search",
            keys = self.search.as_deref(),
            on_change = BindSearch,
            on_clear = ClearSearch,
        ),
    },
},
search: if let Some(keys) = &self.search {
    Shortcut(keys, on_press = Search)
},
```

- Paths nest: the switch above is `general/launch/control`. Rows from a keyed
  `for` keep their widgets by key.
- A switch in a row shows no label of its own, since the row's title names
  it; the label stays its name for assistive tech.
- `NavigationRow` is a row that goes somewhere: its title, a `value` before a
  chevron, and `on_press`. In `Pages`, push the page under it in `handle`.
  Assistive tech hears the title and the value.
- `ShortcutRecorder` shows `keys` as key caps, or "Record shortcut". A click,
  Enter or Space starts recording; the next key with Mod, Ctrl, Alt or Cmd,
  or a lone F1–F24, goes to `on_change` written the way `Shortcut` takes it
  (`"Mod+Shift+K"`). Escape stops, Backspace or Delete sends `on_clear`, and
  Tab or a click elsewhere stops. While it records, the window's shortcuts
  stand down. Recording the keys it already shows sends nothing.
- `keys` takes text or an `Option` of it. It records one step; a chord such as
  `"Mod+K Mod+S"` in `keys` is a problem.

## Menu bar

`MenuBar` holds the app's menus: File, Edit, View and so on, each a `Menu`.
Put it first in the view.

```rust
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act { New, Save, Zoom(bool) }

#[view]
fn view(dirty: bool, zoomed: bool) -> View<Act> {
    Column {
        menus: MenuBar {
            file: Menu {
                label: "File",
                new: MenuItem("New", keys = "Mod+N", on_pick = New),
                save: MenuItem("Save", keys = "Mod+S", enabled = dirty, on_pick = Save),
            },
            view: Menu {
                label: "View",
                zoom: MenuItem("Zoom", checked = zoomed, on_pick = Zoom(!zoomed)),
            },
        },
        body: Text("..."),
    }
}
# assert!(matches!(view(true, false).press("menus/file/save"), Some(Act::Save)));
```

- On macOS and Windows it is the window's native menu bar and takes no room
  in the view. macOS puts the usual application menu (About, Hide, Quit) in
  front of it.
- Linux has no native bar, so there the menus are a row of quiet buttons
  where `MenuBar` is.
- Items take what they take in any `Menu`: `keys`, `checked`, `enabled`,
  nested menus, `Divider`s and `Text` headings. The kit binds `keys` on
  every platform, and the native bar shows a one-step chord beside its item.
- An item's path is under the bar's on every platform: `press menus/file/new`
  picks it, as the platform would. Each change to the view changes the
  native bar; a bar that leaves the view leaves the window.
- The native bar is built for macOS and Windows but not yet checked on them
  in this repository.

## Command palette

`Palette` is a search field over the app's commands. Its keys open it (Mod+K
unless you say otherwise) over the middle of the window; typing filters,
arrows move, Enter picks and Escape closes. Either way, focus goes back where
it was.

```rust
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act { Theme(bool), Open(usize) }

#[view]
fn commands(dark: bool, recent: &[String]) -> View<Act> {
    Palette {
        theme: MenuItem("Toggle dark mode", keys = "Mod+Shift+D", on_pick = Theme(!dark)),
        heading: Text("Recent"),
        recent: for (i, name) in recent.iter().enumerate() {
            MenuItem(name, key = i, on_pick = Open(i))
        },
    }
}
# assert!(matches!(commands(false, &[]).press("theme"), Some(Act::Theme(true))));
```

- It lists every item in the view's `MenuBar` first, grouped by menu, so the
  menus are searchable for free. `menus = false` leaves them out.
- Its own children are what a `Menu` holds. A `Text` heading groups the items
  after it, and a nested `Menu`'s label groups its items.
- Disabled items are listed and can't be picked. Items' `keys` work without
  opening it, and show beside them.
- `keys = ".."` and `placeholder = ".."` change how it opens and what the
  empty field says. One palette a window; not in a `List` row.
- In scripts, `press palette` opens it, `type palette "zoo"` and `key enter`
  pick the first match, and `press palette/theme` moves down to that command
  and picks it.

## Cards, callouts, sheets and toolbars

A `Card` groups what is in it on a raised panel under an optional title. A
`Callout` tells the user something in a `tone`. A `Sheet` slides in from an
edge over a dimmed backdrop while `open` is true. A `Toolbar` is a row of
`IconButton`s.

```rust
use rndr_kit::{view, View};

#[derive(Clone)]
enum Act { Refresh, Filters, Close, Hide }

#[view]
fn dashboard(filters: bool, warn: bool) -> View<Act> {
    Column {
        height: Fill,
        tools: Toolbar {
            label: "Dashboard",
            refresh: IconButton(RefreshCw, label = "Refresh", keys = "Mod+R", on_press = Refresh),
            filters: IconButton(SlidersHorizontal, label = "Filters", on_press = Filters),
        },
        note: if warn {
            Callout {
                tone: Warning,
                title: "Reports are 2 days behind",
                text: "Figures after Tuesday are estimates.",
                on_dismiss: Hide,
            }
        },
        revenue: Card {
            title: "Revenue",
            figure: Text("$48,200", role = Title),
        },
        filters: Sheet {
            title: "Filters",
            open: filters,
            edge: Right,
            on_close: Close,
            unread: Text("Only unread"),
        },
    }
}
# assert!(matches!(dashboard(false, true).press("note/dismiss"), Some(Act::Hide)));
# assert!(matches!(dashboard(true, false).press("filters/backdrop"), Some(Act::Close)));
# assert!(matches!(dashboard(false, false).shortcut("Mod+R"), Some(Act::Refresh)));
```

- A card fills the width it is given, so cards in a `Row` share it; `width`
  sets its own. Its title is a heading, and none shows when it is empty. A
  card is not a button: put a `Button` in it.
- A callout's title starts with what its tone means, `"Warning: "`, so it
  never relies on colour. `text` is its message; children go under it. With
  `on_dismiss` it has a close button at `note/dismiss`, and the app takes it
  out of the view.
- A sheet covers its parent, so put it in a container that fills the window,
  not in a `Scroll`. It comes from the `Bottom` (the default), `Left` or
  `Right`, `size` points out (320 by default). Opening it moves focus in;
  closing it gives focus back.
- Escape while the sheet has focus, a press on its backdrop
  (`filters/backdrop`) or a drag that shuts it sends `on_close`, and the app
  sets `open` to false. Without `on_close` it stays out until the app closes
  it, as a `Dialog` does.
- A toolbar is one row while every button fits the room its parent gives
  it, and stacks them, full width, when they don't; none is hidden. `label`
  names it for assistive tech ("Commands" otherwise).
- An `IconButton` starts with a Lucide `Icon` variant, `IconButton(Plus,
  ..)`. Its `label` is required: assistive tech reads it and its tooltip
  shows it. Outside a toolbar it is as wide as its icon. `rndr_ui` has no
  toggled state for it yet, so a button that switches something shows that
  with its `variant`, or elsewhere, such as in a `Badge`.

## Testing

Three levels, from cheapest:

1. **The view alone.** `view.press(path)`, `input`, `submit`, `check`,
   `choose`, `slide`, `close` and `shortcut(keys)` return the action that
   doing so would send, or `None` when it is disabled or not there. No world,
   no window.
2. **`handle` alone.** Call it with `&mut Cx::new()`; `cx.len()` says what it
   asked for.
3. **The `Harness`.** The real widgets, input, focus, layout, timers and tasks,
   headless and on a fake clock:

```rust
use rndr_kit::{view, Cx, Harness, UiConsumer, View};

#[derive(Default)]
struct Notes {
    draft: String,
    notes: Vec<String>,
}

#[derive(Clone)]
enum Act {
    Draft(String),
    Add,
}

impl UiConsumer for Notes {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            draft: TextField("Note", value = &self.draft, on_change = Draft),
            add: Button("Add", enabled = !self.draft.is_empty(), on_press = Add),
            notes: for (i, note) in self.notes.iter().enumerate() {
                Text(note, key = i)
            },
        }
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        match action {
            Act::Draft(text) => self.draft = text,
            Act::Add => {
                self.notes.push(std::mem::take(&mut self.draft));
                cx.focus("draft");
            }
        }
    }
}

let mut ui = Harness::new(Notes::default());
ui.run(
    "type draft Buy milk
     press add
     expect notes/0 \"Buy milk\"
     expect focus draft",
)
.unwrap();
assert!(ui.screen().draft.is_empty());
```

The same commands drive any `Shell` app with `--script FILE`:

| Command | Does |
| --- | --- |
| `press PATH` | Clicks a button, checkbox, switch or sidebar row, or picks a menu item, opening its menus |
| `rightclick PATH` | Right-clicks, opening the context menu around `PATH` |
| `point PATH` / `point away` | Rests the pointer on `PATH` without pressing, as for a hover card / takes it off the screen |
| `drag PATH before\|after\|into PATH` | Drags a list row or tree node onto another, as for `on_move` |
| `drag PATH X,Y ..` | Drags on a `Canvas` or `Slider`, in points from its top left |
| `drag PATH left\|right\|above\|below PATH` | Drags a workspace document by its tab onto that edge of another's pane, splitting it |
| `hover PATH FILE ..` / `hover off` | Drags files from the desktop over `PATH` / away again |
| `drop PATH FILE ..` | Drags files from the desktop onto `PATH` and lets go |
| `type PATH TEXT` | Focuses a field and types |
| `key COMBO` | `enter`, `escape`, `tab`, `shift+tab`, `mod+s`, `shift+f10`, … |
| `set PATH NUMBER` / `choose PATH LABEL` | Moves a slider or a split's sash / picks an option, tab or sidebar row |
| `hold COMBO` / `release COMBO` | Keeps a key down, as in a game / lets it go |
| `wait MS` / `settle` | Lets time pass / runs until every effect has come back |
| `file PATH` / `file cancel` | Answers the open or save dialog the screen asked for |
| `clipboard TEXT` | Puts text on the clipboard |
| `expect PATH [TEXT]` / `gone PATH` | Fails unless `PATH` is there and shows `TEXT` / fails if it is there |
| `expect focus PATH` / `expect clipboard TEXT` | Fails unless focus or the clipboard is as written |
| `tree` / `snap FILE.png` | Prints the tree / draws the screen (`snap` needs the window shell) |

A failed command says which line, what it expected and what is there instead:
"nothing at `query`; there is boom, status, stop".

## When something can't be shown

A widget `rndr_ui` refuses, such as one with a blank label, does not stop the
rest of the view. It is left out (or kept
as it was, if it was already on screen) and reported as a `Problem` with its
path. `rndr_kit::problems::<Screen>(world)` lists them, and `--tree` and
`Harness::tree` end with them:

```text
! list/rows/0/open: InvalidProps
```

## Limits

- Checked headlessly and by CI on Linux, macOS and Windows. Native interaction
  by hand, IME composition, screen readers, the macOS shortcut glyphs and the
  OS clipboard round trip have not been checked on real machines.
- A keyed row that leaves fades out where it was, lifted out of the list so the
  rows after it glide into its place. Any other node that leaves fades in
  place, and what is below it moves up when the fade ends.
