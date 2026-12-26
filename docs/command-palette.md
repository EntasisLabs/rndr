# Command palette

`rndr_ui::palette::CommandPalette` is a focus-scoped combobox. It is a text
field over a uniform [`ListView::mount_virtual`](virtual-list.md) list, opened
as an [`AnchoredPopup`] on the next [`Layer`]. The popup is the focus scope:
Tab and Escape belong to that scope, a higher modal blocks it, and leaving the
scope closes it. `open_popup` installs the layer and the modal. The palette
does not add a second input dispatcher.

Headless Sim tests cover the contract below. They do not certify VoiceOver,
Narrator, Orca, or a physical keyboard.

## Mount and dismiss

```rust
let palette = CommandPalette::mount(world, anchor, UiId(1), PaletteProps::new("Commands"))
    .expect("anchor");
palette.set_commands(world, &commands).expect("commands");
palette.open(world);
```

The anchor needs a `Layout`. Escape returns focus to it, so it should be able
to take focus. `PaletteHandle::close` does the same. A higher modal refuses
`open`. `PaletteDismissed` is visible to Update on that frame.

`PaletteHandle::set_defer_escape(true)` leaves Escape unconsumed and leaves
the popup open. A host uses that when the field is temporarily a prompt and
Escape means something else. Repeat, release, synthetic, and modified Escape
still do not close the popup.

## Keyboard

Focus stays on the field. Arrow, Page Up, Page Down, Home, and End move the
active command and reveal it. Enter activates it and does not close the
palette. The host decides what activation means.

Each new query starts from its first match. A host that shows other results for
the same text, such as another scope, calls `activate_first` after them.

`PaletteActivated` for Enter is visible to Update on that frame. A pointer
double-click also activates. That event is observed in Update, so
`PaletteActivated` for the click is visible on the following frame.
`CollectionEvent::Activated` on the list is visible in Update for both.

Shift, Alt, and Command chords are not stolen, so a prompt can still use
Shift+Enter. An IME preedit or commit does not move or activate.

While `set_suspended(true)`, typing and those movement keys stay with the
field. The palette example uses that for Ask.

## Filter, modes, and async results

The default matcher is `fuzzy_match`. Lower scores sort first. Case and
diacritics fold. An exact accent match sorts ahead of the same letters with
the accent folded off. Match ranges are byte spans in the title, and the row
highlights them. `set_matcher` replaces it. `None` hides the command in
synchronous mode.

A synchronous catalog filters on each edit. Sections stay together: group
order follows the best score in the group, and rows inside a group stay in
score order. A header is not a command. Its id has the high bit set
(`is_section`). Arrows skip it. Enter does not activate it.

`modes` on a command is empty for the unprefixed mode only. A non-empty list
is the prefixes that show it. The host chooses the prefixes with `set_modes`,
for example `>`. The first character selects the mode. The filter text is the
rest, with one leading space removed. `PaletteQueryChanged` carries the text,
the filter, the mode, and the epoch. It is visible on the following frame.

`set_async(true)` does not replace the visible rows when the field changes. It
sets the loading line and bumps the epoch. `resolve(epoch, commands)` applies
that generation and clears loading. An older epoch returns `Ok(false)` and
changes nothing. Invalid commands are refused before mutation. The host owns
the search task. The palette example's feed is one such host: a slow reply
cannot replace a newer query.

Empty and loading are different. A finished query with no rows shows
`PaletteProps::empty`. Waiting for `resolve` shows `PaletteProps::loading`,
including while the previous rows are still on screen. The status line is a
polite live region.

## Rows

Each command can carry a Lucide `Icon`, drawn as that icon's Private Use
scalar, and a shortcut string. The shortcut is a hint. The palette does not
bind it. The accessible name is the title. Disabled commands stay visible and
are not activated.

A command can also carry an `image` (a texture id, drawn round in place of the
icon), a `badge` with a `BadgeTone`, and a `verb`. The active row shows
"↵ Verb" in place of its shortcut. `indent` sets a row's icon or image in from
the edge, for nested results; the host decides which rows are on show. A `subtitle` shows as a second line only
when `PaletteProps::subtitle_row_height` is set. That switches the list to the
variable-height mount, so rows with a subtitle take that height and the rest
keep `row_height`. The choice is fixed at the first mount. The description
joins the subtitle, badge and shortcut.

## Launcher layout

`PaletteProps::placement` is `Anchored` (under the anchor) or `Centered`:
centered across the window, 9% of its height from the top (56 to 112 points),
over the same dimmed backdrop a dialog draws. A press outside still dismisses
it.

The palette keeps three empty containers. The host mounts its own widgets
into them and the palette owns only their place and visibility:

- `header`, a row between the field and the results, for scope or lens tabs.
  It shows while it has a visible child.
- `detail`, a column beside the list, `detail_width` wide and as tall as the
  list, for a preview of the active command. `None` hides it. The host reads
  `active()` and fills it.
- `body`, a column as tall as the list. `set_body(PaletteBody::Custom)` shows
  it in place of the list, detail and status line, for a tree, a transcript or
  a form. The field keeps focus and typing, and edits still send
  `PaletteQueryChanged`. Arrows and Enter no longer move or activate commands.
  `set_body(PaletteBody::Results)` brings the list back.

`set_keys(Some(hook))` installs a host key hook. It sees each key the
field would, Escape and Tab included, before the palette and the popup scope.
Returning `true` consumes the key. A declined key goes on as usual, so a
declined Escape still dismisses. Chords with Ctrl, Command or Alt never reach
focused widgets and stay with the app's shortcuts.

## Accessibility

The field is a combobox: expanded while the popup is open, `controls` the
list, and `active_descendant` is the realized active option. While the custom
body shows, it controls the body and has no active descendant; the body's own
widgets carry their semantics. Focus stays on
the field. The value is the field text. The list is a listbox labelled by the
field. Each command row is an option. A section row is a group. The platform
bridge publishes `active_descendant` on the AccessKit node.

Only realized rows exist in the tree. A full offscreen collection is not
claimed.

## Example

`cargo run -p palette` is the window, tray, and global hotkey. It calls this
component. Ask Medousa, the feed, and the tray stay in the example.

`cargo run -p spotlight` is the launcher layout: centered, lens tabs in the
header with Tab and Shift+Tab through `set_keys`, two-line rows, a preview in
the detail column, and an Activity lens on the custom body.
`-- --export file.png [--activity]` writes a capture.

```sh
cargo test --offline --locked -p rndr_ui --test all palette::
cargo test --offline --locked -p palette
```
