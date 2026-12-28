//! A view as indented text, for tests and for reading a screen without one.

use std::fmt::Write;

use rndr_core::{Items, Justify, Size};
use rndr_ui::controls::ButtonVariant;
use rndr_ui::UiColor;

use crate::element::{ColorPicker, ColorWell, Element, Stack};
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
                    // Pages under the top one are mounted but not shown.
                    let covered = match &self.element {
                        Element::Pages(_) => rows.list.len().saturating_sub(1),
                        _ => 0,
                    };
                    for (i, (key, view)) in rows.list.iter().enumerate() {
                        path.truncate(list);
                        path.push('/');
                        path.push_str(&key.to_string());
                        if i < covered {
                            lines.push(Line {
                                path: path.clone(),
                                depth: depth + 2,
                                label: format!("[{key}] "),
                                text: "covered".to_string(),
                            });
                            continue;
                        }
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
            Element::Column(s) => stack(out, "Column", s, Size::Hug),
            Element::Row(s) => stack(out, "Row", s, Size::Hug),
            Element::Scroll(s) => stack(out, "Scroll", s, Size::Fill),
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
                if b.variant != ButtonVariant::Secondary {
                    put(out, format_args!(" variant={:?}", b.variant));
                }
                flag(out, "disabled", !b.enabled);
                flag(out, "on_press", b.on_press.is_some());
                if let Some(tip) = &b.tooltip {
                    put(out, format_args!(" tooltip={tip:?}"));
                }
                if let Some(keys) = &b.keys {
                    put(out, format_args!(" keys={keys:?}"));
                }
            }
            Element::Shortcut(s) => {
                put(out, format_args!("Shortcut {:?}", s.keys));
                flag(out, "disabled", !s.enabled);
                flag(out, "on_press", s.on_press.is_some());
            }
            Element::SettingsSection(s) => {
                put(out, format_args!("SettingsSection {:?}", s.title));
                if !s.detail.is_empty() {
                    put(out, format_args!(" detail={:?}", s.detail));
                }
                number(out, "gap", (s.stack.gap != 0.0).then_some(s.stack.gap));
            }
            Element::SettingsRow(r) => {
                put(out, format_args!("SettingsRow {:?}", r.title));
                if !r.detail.is_empty() {
                    put(out, format_args!(" detail={:?}", r.detail));
                }
            }
            Element::NavigationRow(n) => {
                put(out, format_args!("NavigationRow {:?}", n.title));
                if let Some(value) = &n.value {
                    put(out, format_args!(" value={value:?}"));
                }
                flag(out, "disabled", !n.enabled);
                flag(out, "on_press", n.on_press.is_some());
            }
            Element::ShortcutRecorder(r) => {
                put(out, format_args!("ShortcutRecorder {:?}", r.label));
                if let Some(keys) = &r.keys {
                    put(out, format_args!(" keys={keys:?}"));
                }
                flag(out, "disabled", !r.enabled);
                flag(out, "on_change", r.on_change.is_some());
                flag(out, "on_clear", r.on_clear.is_some());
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
                note(out, f.error.as_deref(), &f.help);
            }
            Element::SearchField(f) => {
                put(out, format_args!("SearchField {:?}", f.label));
                if let Some(value) = &f.value {
                    put(out, format_args!(" value={value:?}"));
                }
                if !f.placeholder.is_empty() {
                    put(out, format_args!(" placeholder={:?}", f.placeholder));
                }
                flag(out, "disabled", !f.enabled);
                flag(out, "on_change", f.on_change.is_some());
                flag(out, "on_submit", f.on_submit.is_some());
            }
            Element::FindBar(f) => {
                put(out, format_args!("FindBar {:?}", f.label));
                if let Some(query) = &f.query {
                    put(out, format_args!(" query={query:?}"));
                }
                if !f.placeholder.is_empty() {
                    put(out, format_args!(" placeholder={:?}", f.placeholder));
                }
                put(out, format_args!(" matches={}", f.matches));
                if let Some(current) = f.at() {
                    put(out, format_args!(" current={current}"));
                }
                flag(out, "on_change", f.on_change.is_some());
                flag(out, "on_next", f.on_next.is_some());
                flag(out, "on_previous", f.on_previous.is_some());
                flag(out, "on_close", f.on_close.is_some());
            }
            Element::MultiSelect(m) => {
                put(
                    out,
                    format_args!("MultiSelect {:?} options={:?}", m.label, m.labels),
                );
                let picked: Vec<&String> = (m.labels.iter().zip(&m.selected))
                    .filter_map(|(label, on)| on.then_some(label))
                    .collect();
                put(out, format_args!(" selected={picked:?}"));
                flag(out, "disabled", !m.enabled);
                flag(out, "on_change", m.on_change.is_some());
                note(out, m.note.error.as_deref(), &m.note.help);
            }
            Element::Checkbox(c) => {
                put(out, format_args!("Checkbox {:?}", c.label));
                flag(out, "checked", c.checked);
                flag(out, "disabled", !c.enabled);
                flag(out, "on_change", c.on_change.is_some());
                note(out, c.note.error.as_deref(), &c.note.help);
            }
            Element::Switch(c) => {
                put(out, format_args!("Switch {:?}", c.label));
                flag(out, "checked", c.checked);
                flag(out, "disabled", !c.enabled);
                flag(out, "on_change", c.on_change.is_some());
                note(out, c.note.error.as_deref(), &c.note.help);
            }
            Element::Select(c) => {
                put(
                    out,
                    format_args!("{:?} {:?} options={:?}", c.look, c.label, c.labels),
                );
                if let Some(label) = c.selected.and_then(|i| c.labels.get(i)) {
                    put(out, format_args!(" selected={label:?}"));
                }
                flag(out, "disabled", !c.enabled);
                flag(out, "on_change", c.on_change.is_some());
                note(out, c.note.error.as_deref(), &c.note.help);
            }
            Element::ComboBox(c) => {
                put(
                    out,
                    format_args!("ComboBox {:?} options={:?}", c.label, c.labels),
                );
                if let Some(label) = c.selected.and_then(|i| c.labels.get(i)) {
                    put(out, format_args!(" selected={label:?}"));
                }
                if !c.placeholder.is_empty() {
                    put(out, format_args!(" placeholder={:?}", c.placeholder));
                }
                if c.width != 280.0 {
                    put(out, format_args!(" width={}", c.width));
                }
                flag(out, "disabled", !c.enabled);
                flag(out, "on_change", c.on_change.is_some());
                flag(out, "on_text", c.on_text.is_some());
                flag(out, "on_submit", c.on_submit.is_some());
                note(out, c.note.error.as_deref(), &c.note.help);
            }
            Element::Divider => out.push_str("Divider"),
            Element::TextArea(a) => {
                put(out, format_args!("TextArea {:?}", a.label));
                note(out, a.error.as_deref(), &a.help);
                if let Some(value) = &a.value {
                    put(out, format_args!(" value={value:?}"));
                }
                if !a.placeholder.is_empty() {
                    put(out, format_args!(" placeholder={:?}", a.placeholder));
                }
                if (a.min_lines, a.max_lines) != (3, 8) {
                    put(
                        out,
                        format_args!(" lines={}..={}", a.min_lines, a.max_lines),
                    );
                }
                flag(out, "on_change", a.on_change.is_some());
            }
            Element::Tabs(t) => {
                put(out, format_args!("Tabs {:?}", t.label));
                if let Some(i) = t.selected {
                    put(out, format_args!(" selected={i}"));
                }
                flag(out, "disabled", !t.enabled);
                flag(out, "on_select", t.on_select.is_some());
                flag(out, "invalid", !t.valid);
            }
            Element::Menu(m) => {
                put(out, format_args!("Menu {:?}", m.label));
                flag(out, "disabled", !m.enabled);
                if let Some(tip) = &m.tooltip {
                    put(out, format_args!(" tooltip={tip:?}"));
                }
            }
            Element::ContextMenu(m) => {
                put(out, format_args!("ContextMenu"));
                flag(out, "disabled", !m.enabled);
            }
            Element::MenuItem(i) => {
                put(out, format_args!("MenuItem {:?}", i.label));
                if let Some(shortcut) = &i.shortcut {
                    put(out, format_args!(" shortcut={shortcut:?}"));
                }
                if let Some(keys) = &i.keys {
                    put(out, format_args!(" keys={keys:?}"));
                }
                match i.checked {
                    Some(true) => put(out, format_args!(" [checked]")),
                    Some(false) => put(out, format_args!(" [unchecked]")),
                    None => {}
                }
                flag(out, "danger", i.danger);
                flag(out, "disabled", !i.enabled);
                flag(out, "on_pick", i.on_pick.is_some());
            }
            Element::Toast(t) => {
                put(out, format_args!("Toast {:?}", t.message));
                if let Some(undo) = &t.undo {
                    put(out, format_args!(" undo={undo:?}"));
                }
                number(out, "seconds", (t.seconds != 4.0).then_some(t.seconds));
                flag(out, "on_undo", t.on_undo.is_some());
                flag(out, "on_close", t.on_close.is_some());
            }
            Element::Dialog(d) => {
                put(out, format_args!("Dialog {:?}", d.title));
                number(out, "gap", (d.stack.gap != 12.0).then_some(d.stack.gap));
                flag(out, "on_close", d.on_close.is_some());
            }
            Element::Card(c) => {
                out.push_str("Card");
                if !c.title.is_empty() {
                    put(out, format_args!(" {:?}", c.title));
                }
                if !matches!(c.width, Size::Fill) {
                    put(out, format_args!(" width={:?}", c.width));
                }
                number(out, "gap", (c.stack.gap != 8.0).then_some(c.stack.gap));
            }
            Element::Callout(c) => {
                put(out, format_args!("Callout {:?}", c.title));
                if c.tone != rndr_ui::Feedback::Info {
                    put(out, format_args!(" tone={:?}", c.tone));
                }
                if !c.text.is_empty() {
                    put(out, format_args!(" text={:?}", c.text));
                }
                number(out, "gap", (c.stack.gap != 8.0).then_some(c.stack.gap));
                flag(out, "on_dismiss", c.on_dismiss.is_some());
            }
            Element::Sheet(s) => {
                put(out, format_args!("Sheet {:?}", s.title));
                flag(out, "open", s.open);
                if s.edge != rndr_ui::sheet::SheetEdge::Bottom {
                    put(out, format_args!(" edge={:?}", s.edge));
                }
                number(out, "size", (s.size != 320.0).then_some(s.size));
                number(out, "gap", (s.stack.gap != 12.0).then_some(s.stack.gap));
                flag(out, "on_close", s.on_close.is_some());
            }
            Element::Toolbar(t) => {
                out.push_str("Toolbar");
                if !t.label.is_empty() {
                    put(out, format_args!(" {:?}", t.label));
                }
            }
            Element::IconButton(b) => {
                put(out, format_args!("IconButton {:?} {:?}", b.icon, b.label));
                if b.variant != ButtonVariant::Quiet {
                    put(out, format_args!(" variant={:?}", b.variant));
                }
                if let Some(tip) = &b.tooltip {
                    put(out, format_args!(" tooltip={tip:?}"));
                }
                if let Some(keys) = &b.keys {
                    put(out, format_args!(" keys={keys:?}"));
                }
                flag(out, "disabled", !b.enabled);
                flag(out, "on_press", b.on_press.is_some());
            }
            Element::Table(t) => {
                put(out, format_args!("Table {:?}", t.label));
                if let Some(sort) = t.sort {
                    let way = if sort.ascending { "up" } else { "down" };
                    put(out, format_args!(" sort={}:{way}", sort.column));
                }
                flag(out, "on_select", t.on_select.is_some());
                flag(out, "on_activate", t.on_activate.is_some());
                flag(out, "on_sort", t.on_sort.is_some());
            }
            Element::TableColumn(c) => {
                put(
                    out,
                    format_args!("TableColumn {:?} width={}", c.label, c.width),
                );
                if c.align != rndr_core::Items::Start {
                    put(out, format_args!(" align={:?}", c.align));
                }
                flag(out, "sortable", c.sortable);
            }
            Element::DropZone(z) => {
                stack(out, "DropZone", &z.stack, Size::Hug);
                if !z.accepts.is_empty() {
                    put(out, format_args!(" accepts={:?}", z.accepts));
                }
                flag(out, "on_drop", z.on_drop.is_some());
                flag(out, "on_hover", z.on_hover.is_some());
            }
            Element::Form(f) => {
                stack(out, "Form", &f.stack, Size::Hug);
                if f.has_button() {
                    put(out, format_args!(" submit={:?}", f.submit));
                }
                flag(out, "on_submit", f.on_submit.is_some());
            }
            Element::Pages(p) => {
                put(out, format_args!("Pages"));
                if let Some(back) = p.back_to() {
                    put(out, format_args!(" back={back:?}"));
                }
                if p.transition != crate::element::PageTransition::Slide {
                    put(out, format_args!(" transition={:?}", p.transition));
                }
                flag(out, "on_back", p.on_back.is_some());
            }
            Element::Page(p) => {
                put(out, format_args!("Page {:?}", p.title));
                number(out, "gap", (p.stack.gap != 0.0).then_some(p.stack.gap));
                number(
                    out,
                    "padding",
                    (p.stack.padding != 0.0).then_some(p.stack.padding),
                );
            }
            Element::Sidebar(s) => {
                put(out, format_args!("Sidebar {:?} width={}", s.title, s.width));
                if let Some(i) = s.selected {
                    put(out, format_args!(" selected={i}"));
                }
                flag(out, "on_select", s.on_select.is_some());
                flag(out, "invalid", !s.valid);
            }
            Element::SidebarSection(s) => put(out, format_args!("SidebarSection {:?}", s.title)),
            Element::SidebarItem(i) => {
                put(out, format_args!("SidebarItem {:?}", i.label));
                if let Some(icon) = i.icon {
                    put(out, format_args!(" icon={icon:?}"));
                }
                flag(out, "pinned", i.pinned);
            }
            Element::Tree(t) => {
                put(out, format_args!("Tree {:?}", t.label));
                if let Some(i) = t.selected {
                    put(out, format_args!(" selected={i}"));
                }
                flag(out, "on_select", t.on_select.is_some());
                flag(out, "on_activate", t.on_activate.is_some());
                flag(out, "on_move", t.on_move.is_some());
            }
            Element::TreeBranch(b) => {
                put(out, format_args!("TreeBranch {:?}", b.label));
                node_props(out, b.icon, &b.badge, b.enabled);
                flag(out, "open", b.open);
            }
            Element::TreeItem(i) => {
                put(out, format_args!("TreeItem {:?}", i.label));
                node_props(out, i.icon, &i.badge, i.enabled);
            }
            Element::MenuBar(_) => out.push_str("MenuBar"),
            Element::Palette(p) => {
                put(out, format_args!("Palette keys={:?}", p.keys));
                if p.placeholder != crate::element::Palette::<()>::new().placeholder {
                    put(out, format_args!(" placeholder={:?}", p.placeholder));
                }
                if !p.menus {
                    out.push_str(" menus=false");
                }
            }
            Element::Split(s) => {
                put(out, format_args!("Split {:?} ratio={}", s.label, s.ratio));
                flag(out, "vertical", s.vertical);
                number(out, "min", (s.min != 48.0).then_some(s.min));
                flag(out, "on_resize", s.on_resize.is_some());
            }
            Element::CodeEditor(c) => {
                put(
                    out,
                    format_args!("CodeEditor {:?} value={:?}", c.label, c.value),
                );
                for (name, size) in [("width", c.width), ("height", c.height)] {
                    if size != Size::Fill {
                        put(out, format_args!(" {name}={size:?}"));
                    }
                }
                flag(out, "readonly", c.readonly);
                if !c.gutter {
                    put(out, format_args!(" gutter=false"));
                }
                flag(out, "on_change", c.on_change.is_some());
            }
            Element::Diff(d) => {
                put(
                    out,
                    format_args!("Diff {:?} context={}", d.label, d.context),
                );
                let count = |t: &str| t.lines().count();
                put(
                    out,
                    format_args!(" before={}L after={}L", count(&d.before), count(&d.after)),
                );
            }
            Element::DatePicker(d) => {
                put(out, format_args!("DatePicker {:?}", d.label));
                if d.width != Size::Px(280.0) {
                    put(out, format_args!(" width={:?}", d.width));
                }
                let day = |d: rndr_ui::CalendarDate| {
                    let (y, m, d) = d.ymd();
                    format!("{y:04}-{m:02}-{d:02}")
                };
                if let Some(selected) = d.selected {
                    put(out, format_args!(" selected={}", day(selected)));
                }
                if let Some(today) = d.today {
                    put(out, format_args!(" today={}", day(today)));
                }
                if !d.marked.is_empty() {
                    put(out, format_args!(" marked={}", d.marked.len()));
                }
                flag(out, "disabled", !d.enabled);
                flag(out, "on_select", d.on_select.is_some());
            }
            Element::MonthView(m) => {
                put(out, format_args!("MonthView {:?}", m.dates.label));
                if let Some(month) = m.month {
                    put(out, format_args!(" month={}", iso(month)));
                }
                dates(out, &m.dates);
                flag(out, "on_day", m.on_day.is_some());
                flag(out, "on_more", m.on_more.is_some());
            }
            Element::HourGrid(h) => {
                put(
                    out,
                    format_args!("HourGrid {:?} days={}", h.dates.label, h.days),
                );
                if let Some(first) = h.first {
                    put(out, format_args!(" first={}", iso(first)));
                }
                if let Some(now) = h.now {
                    put(out, format_args!(" now={now}"));
                }
                dates(out, &h.dates);
                flag(out, "on_slot", h.on_slot.is_some());
                flag(out, "on_move", h.on_move.is_some());
                flag(out, "on_create", h.on_create.is_some());
            }
            Element::CalendarEvent(e) => {
                put(out, format_args!("CalendarEvent {:?}", e.title));
                if let Some(day) = e.day {
                    put(out, format_args!(" day={}", iso(day)));
                }
                if let Some(last) = e.last {
                    put(out, format_args!(" last={}", iso(last)));
                }
                for (name, minute) in [("start", e.start), ("end", e.end)] {
                    if let Some(minute) = minute {
                        put(out, format_args!(" {name}={minute}"));
                    }
                }
                if let Some(time) = &e.time {
                    put(out, format_args!(" time={time:?}"));
                }
                flag(out, "fixed", e.fixed);
            }
            Element::ColorPicker(ColorPicker(c)) | Element::ColorWell(ColorWell(c)) => {
                let name = match &self.element {
                    Element::ColorPicker(_) => "ColorPicker",
                    _ => "ColorWell",
                };
                let hex = rndr_ui::color_hex(c.value);
                put(out, format_args!("{name} {:?} value={hex}", c.label));
                if !c.swatches.is_empty() {
                    put(out, format_args!(" swatches={}", c.swatches.len()));
                }
                flag(out, "on_change", c.on_change.is_some());
                flag(out, "on_commit", c.on_commit.is_some());
            }
            Element::Avatar(a) => {
                put(out, format_args!("Avatar {:?} size={}", a.name, a.size));
                if let Some(status) = a.status {
                    put(out, format_args!(" status={status:?}"));
                }
                flag(out, "image", a.image.is_some());
            }
            Element::Avatars(a) => put(out, format_args!("Avatars max={} size={}", a.max, a.size)),
            Element::Conversation(c) => {
                put(out, format_args!("Conversation {:?}", c.label));
                flag(out, "names", c.names);
                if c.max_width != 760.0 {
                    put(out, format_args!(" max_width={}", c.max_width));
                }
            }
            Element::Message(m) => {
                put(out, format_args!("Message {:?}", m.text));
                flag(out, "own", m.own);
                if !m.sender.is_empty() {
                    put(out, format_args!(" sender={:?}", m.sender));
                }
                put(out, format_args!(" at={}", m.at));
                for (name, text) in [("day", &m.day), ("time", &m.time)] {
                    if !text.is_empty() {
                        put(out, format_args!(" {name}={text:?}"));
                    }
                }
            }
            Element::ImageZoom(z) => {
                put(out, format_args!("ImageZoom {:?}", z.label));
                if let Some([w, h]) = z.size {
                    put(out, format_args!(" size={w}x{h}"));
                }
                let v = z.view;
                if v != rndr_ui::ZoomPan::FIT {
                    put(out, format_args!(" zoom={} center={:?}", v.zoom, v.center));
                }
                if z.max_zoom != 8.0 {
                    put(out, format_args!(" max_zoom={}", z.max_zoom));
                }
                flag(out, "on_change", z.on_change.is_some());
                flag(out, "on_commit", z.on_commit.is_some());
            }
            Element::Inspector(i) => {
                put(out, format_args!("Inspector {:?}", i.label));
                if let Some(object) = &i.object {
                    put(out, format_args!(" object={object}"));
                }
            }
            Element::Group(g) => put(out, format_args!("Group {:?}", g.label)),
            Element::Property(p) => {
                use crate::element::PropKind;
                use rndr_ui::data::PropertyValue;
                let kind = match &p.kind {
                    PropKind::Text { .. } => "TextProperty",
                    PropKind::Number { .. } => "NumberProperty",
                    PropKind::Bool => "BoolProperty",
                    PropKind::Choice(_) => "ChoiceProperty",
                };
                put(out, format_args!("{kind} {:?}", p.label));
                match (&p.kind, &p.value) {
                    (_, PropertyValue::Text(t)) => put(out, format_args!(" value={t:?}")),
                    (_, PropertyValue::Number(n)) => put(out, format_args!(" value={n}")),
                    (_, PropertyValue::Boolean(b)) => flag(out, "checked", *b),
                    (PropKind::Choice(labels), PropertyValue::Choice(id)) => {
                        let label = labels.get((*id as usize).wrapping_sub(1));
                        put(out, format_args!(" options={}", labels.len()));
                        if let Some(label) = label {
                            put(out, format_args!(" selected={label:?}"));
                        }
                    }
                    _ => {}
                }
                match &p.kind {
                    PropKind::Text { max } if *max != 1024 => put(out, format_args!(" max={max}")),
                    PropKind::Number { min, max } => put(out, format_args!(" min={min} max={max}")),
                    _ => {}
                }
                if let Some(error) = &p.error {
                    put(out, format_args!(" error={error:?}"));
                }
                flag(out, "readonly", p.readonly);
                flag(out, "disabled", !p.enabled);
                flag(out, "on_commit", p.on_commit.is_some());
            }
            Element::Workspace(w) => {
                put(out, format_args!("Workspace {:?}", w.label));
                if let Some(key) = &w.selected {
                    put(out, format_args!(" selected={key}"));
                }
                flag(out, "on_select", w.on_select.is_some());
                flag(out, "on_close", w.on_close.is_some());
            }
            Element::Document(d) => {
                put(out, format_args!("Document {:?}", d.label));
                if let Some(icon) = d.icon {
                    put(out, format_args!(" icon={icon:?}"));
                }
                flag(out, "dirty", d.dirty);
                number(out, "gap", (d.stack.gap != 0.0).then_some(d.stack.gap));
                number(
                    out,
                    "padding",
                    (d.stack.padding != 0.0).then_some(d.stack.padding),
                );
            }
            Element::Tab(t) => {
                put(out, format_args!("Tab {:?}", t.label));
                number(out, "gap", (t.stack.gap != 0.0).then_some(t.stack.gap));
                number(
                    out,
                    "padding",
                    (t.stack.padding != 0.0).then_some(t.stack.padding),
                );
            }
            Element::Accordion(a) => {
                out.push_str("Accordion");
                flag(out, "single", a.single);
            }
            Element::AccordionSection(s) => {
                put(out, format_args!("AccordionSection {:?}", s.title));
                match s.open {
                    Some(true) => out.push_str(" [open]"),
                    Some(false) => out.push_str(" [closed]"),
                    None => {}
                }
                flag(out, "on_toggle", s.on_toggle.is_some());
                number(out, "gap", (s.stack.gap != 0.0).then_some(s.stack.gap));
                number(
                    out,
                    "padding",
                    (s.stack.padding != 0.0).then_some(s.stack.padding),
                );
            }
            Element::Composer(c) => {
                put(out, format_args!("Composer {:?}", c.label));
                if let Some(value) = &c.value {
                    put(out, format_args!(" value={value:?}"));
                }
                if !c.placeholder.is_empty() {
                    put(out, format_args!(" placeholder={:?}", c.placeholder));
                }
                flag(out, "disabled", !c.enabled);
                flag(out, "on_change", c.on_change.is_some());
                flag(out, "on_submit", c.on_submit.is_some());
            }
            Element::Progress(p) => match p.value {
                Some(v) => put(out, format_args!("Progress {:?} value={v}", p.label)),
                None => put(out, format_args!("Progress {:?} busy", p.label)),
            },
            Element::Spinner(p) => put(out, format_args!("Spinner {:?} size={}", p.label, p.size)),
            Element::ProgressRing(p) => {
                put(
                    out,
                    format_args!("ProgressRing {:?} size={}", p.label, p.size),
                );
                if let Some(value) = p.value {
                    put(out, format_args!(" value={value}"));
                }
            }
            Element::Skeleton(s) => {
                put(out, format_args!("Skeleton"));
                if s.width != Size::Fill {
                    put(out, format_args!(" width={:?}", s.width));
                }
                if s.height != 14.0 {
                    put(out, format_args!(" height={}", s.height));
                }
            }
            Element::FlipCard(c) => {
                out.push_str("FlipCard");
                if c.axis != crate::element::FlipAxis::Horizontal {
                    put(out, format_args!(" axis={:?}", c.axis));
                }
                flag(out, "flipped", c.flipped);
            }
            Element::SplitFlap(f) => {
                put(out, format_args!("SplitFlap {:?}", f.value));
                if f.cells > 0 {
                    put(out, format_args!(" cells={}", f.cells));
                }
                flag(out, "cycle", f.cycle);
            }
            Element::RollingNumber(n) => put(
                out,
                format_args!("RollingNumber {:?} role={:?}", n.text, n.role),
            ),
            Element::List(l) => {
                put(
                    out,
                    format_args!("List {:?} row_height={}", l.label, l.row_height),
                );
                if let Some(key) = &l.selected {
                    put(out, format_args!(" selected={key}"));
                }
                flag(out, "on_select", l.on_select.is_some());
                flag(out, "on_activate", l.on_activate.is_some());
                flag(out, "on_move", l.on_move.is_some());
            }
            Element::Image(i) => {
                put(out, format_args!("Image {}x{}", i.width, i.height));
                if let Some(label) = &i.label {
                    put(out, format_args!(" label={label:?}"));
                }
                number(out, "radius", (i.radius != 0.0).then_some(i.radius));
            }
            Element::Badge(b) => {
                put(out, format_args!("Badge {:?}", b.text));
                if b.tone != rndr_ui::BadgeTone::Neutral {
                    put(out, format_args!(" tone={:?}", b.tone));
                }
            }
            Element::Keybind(k) => put(out, format_args!("Keybind {:?}", k.keys)),
            Element::HoverCard(h) => {
                put(out, format_args!("HoverCard {:?}", h.label));
                number(out, "width", (h.width != 300.0).then_some(h.width));
            }
            Element::Spacer(size) => {
                out.push_str("Spacer");
                number(out, "size", *size);
            }
            Element::Slider(c) => {
                let name = if c.stepper { "NumberField" } else { "Slider" };
                put(out, format_args!("{name} {:?} value={}", c.label, c.value));
                if (c.min, c.max, c.step) != (0.0, 100.0, 1.0) {
                    put(
                        out,
                        format_args!(" range={}..={} step={}", c.min, c.max, c.step),
                    );
                }
                flag(out, "disabled", !c.enabled);
                flag(out, "label_hidden", !c.show_label);
                flag(out, "on_change", c.on_change.is_some());
                flag(out, "on_release", c.on_release.is_some());
                note(out, c.note.error.as_deref(), &c.note.help);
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
            Element::Range(r) => {
                put(
                    out,
                    format_args!("Range {:?} low={} high={}", r.label, r.low, r.high),
                );
                if (r.min, r.max, r.step) != (0.0, 100.0, 1.0) {
                    put(
                        out,
                        format_args!(" range={}..={} step={}", r.min, r.max, r.step),
                    );
                }
                flag(out, "disabled", !r.enabled);
                flag(out, "on_change", r.on_change.is_some());
            }
            Element::MonthPicker(m) => {
                put(out, format_args!("MonthPicker {:?}", m.label));
                if let Some(value) = m.value {
                    let (year, month, _) = value.ymd();
                    put(out, format_args!(" value={year:04}-{month:02}"));
                }
                if m.width != Size::Px(280.0) {
                    put(out, format_args!(" width={:?}", m.width));
                }
                flag(out, "disabled", !m.enabled);
                flag(out, "on_change", m.on_change.is_some());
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

fn stack<Action>(out: &mut String, name: &str, s: &Stack<Action>, height: Size) {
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
    if s.height != height {
        put(out, format_args!(" height={:?}", s.height));
    }
    flag(out, "instant", s.instant);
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

/// A tree node's icon, badge and whether it is disabled.
fn node_props(out: &mut String, icon: Option<rndr_core::Icon>, badge: &str, enabled: bool) {
    if let Some(icon) = icon {
        put(out, format_args!(" icon={icon:?}"));
    }
    if !badge.is_empty() {
        put(out, format_args!(" badge={badge:?}"));
    }
    flag(out, "disabled", !enabled);
}

/// A day as `2026-12-25`.
fn iso(day: rndr_ui::CalendarDate) -> String {
    let (y, m, d) = day.ymd();
    format!("{y:04}-{m:02}-{d:02}")
}

/// What a month view and an hour grid share.
fn dates<A>(out: &mut String, d: &crate::element::calendar::Dates<A>) {
    if d.height != Size::Fill {
        put(out, format_args!(" height={:?}", d.height));
    }
    if let Some(selected) = d.selected {
        put(out, format_args!(" selected={}", iso(selected)));
    }
    if let Some(today) = d.today {
        put(out, format_args!(" today={}", iso(today)));
    }
    flag(out, "disabled", !d.enabled);
    flag(out, "on_select", d.on_select.is_some());
    flag(out, "on_navigate", d.on_navigate.is_some());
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

/// A control's error, or else its help.
fn note(out: &mut String, error: Option<&str>, help: &str) {
    match error {
        Some(error) => put(out, format_args!(" error={error:?}")),
        None if !help.is_empty() => put(out, format_args!(" help={help:?}")),
        None => {}
    }
}
