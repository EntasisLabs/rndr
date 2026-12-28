//! Source text: an editor over a document the kit opens, and a diff the kit
//! works out.

use std::hash::{DefaultHasher, Hash, Hasher};

use rndr_core::editing::{DocumentId, EditOrigin, SourceDocuments};
use rndr_core::{Component, Entity, Focus, Input, KeyEvent, Layout, LogicalKey, NamedKey, World};
use rndr_ui::collections::ItemId;
use rndr_ui::diff::{DiffAnnotation, DiffHandle, DiffMarker, DiffProps, DiffRow, DiffView, HunkId};
use rndr_ui::editing::{
    EditorSurface, EditorSurfaceError, EditorSurfaceHandle, EditorSurfaceProps,
};
use rndr_ui::{Typography, UiError, UiId, UiTheme};

use super::{Route, Tree};
use crate::diff::{lines, Op};
use crate::element::{CodeEditor, Diff};

/// An editor's document, and the `value` the view last gave it.
#[derive(Clone)]
struct CodeState {
    doc: DocumentId,
    asked: String,
    editor: Entity,
}
impl Component for CodeState {}

/// What a diff was worked out from, so an unchanged one is not redone.
struct DiffState(u64);
impl Component for DiffState {}

impl<A: Clone + 'static> Tree<A> {
    /// A source editor. Its document lives as long as it does; a new
    /// `value` reloads it.
    pub(super) fn code_editor(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        id: UiId,
        code: CodeEditor<A>,
    ) -> Result<Entity, UiError> {
        if world.resource::<SourceDocuments>().is_none() {
            world.insert_resource(SourceDocuments::default());
        }
        let state = old.and_then(|root| world.get::<CodeState>(root).cloned());
        let fresh = state.is_none();
        let doc = match &state {
            Some(state) => {
                if code.value != state.asked {
                    let docs = world.resource_mut::<SourceDocuments>();
                    if let Some(session) = docs.and_then(|docs| docs.get_mut(state.doc)) {
                        if session.text() != code.value {
                            // Refused while the user composes; the next view tries again.
                            let _ = session.reload(session.revision(), code.value.clone());
                        }
                    }
                }
                state.doc
            }
            None => world
                .resource_mut::<SourceDocuments>()
                .map(|docs| docs.open(code.value.clone()))
                .ok_or(UiError::Stale)?,
        };
        let mut props = EditorSurfaceProps::new(doc, code.label);
        props.readonly = code.readonly;
        props.gutter = code.gutter;
        let handle = match EditorSurface::mount(world, parent, id, props) {
            Ok(handle) => handle,
            Err(error) => {
                if fresh {
                    close(world, doc);
                }
                return Err(match error {
                    EditorSurfaceError::Ui(error) => error,
                    EditorSurfaceError::Edit(_) => UiError::InvalidProps,
                });
            }
        };
        if let Some(layout) = world.get_mut::<Layout>(handle.root) {
            layout.width = code.width;
            layout.height = code.height;
        }
        let asked = code.value;
        let editor = handle.editor;
        world.insert(handle.root, CodeState { doc, asked, editor });
        // Its path names the editor, which takes focus and typing.
        self.targets.insert(handle.root, handle.editor);
        let send = code.on_change;
        self.routes.insert(handle.root, Route::Code { doc, send });
        Ok(handle.root)
    }

    /// The whole text of each editor the user changed this frame.
    pub(crate) fn code_changes(&self, world: &mut World) -> Vec<A> {
        let mut out = Vec::new();
        let Some(docs) = world.resource_mut::<SourceDocuments>() else {
            return out;
        };
        for route in self.routes.values() {
            let Route::Code { doc, send } = route else {
                continue;
            };
            let Some(session) = docs.get_mut(*doc) else {
                continue;
            };
            // Drained even when nobody listens: an undrained document
            // stops taking edits.
            let events: Vec<_> = session.drain_events().collect();
            let by_user = events.iter().any(|e| e.origin != EditOrigin::Reload);
            if let Some(send) = send.as_ref().filter(|_| by_user) {
                out.push(send(session.text().to_string()));
            }
        }
        out
    }

    /// A diff of two texts, worked out again only when they change.
    pub(super) fn diff(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        id: UiId,
        diff: Diff,
    ) -> Result<Entity, UiError> {
        let mut hash = DefaultHasher::new();
        (
            &diff.label,
            &diff.before,
            &diff.after,
            diff.context,
            &diff.empty,
        )
            .hash(&mut hash);
        let made = hash.finish();
        let same = old.filter(|root| world.get::<DiffState>(*root).is_some_and(|s| s.0 == made));
        if let Some(root) = same {
            self.routes.insert(root, Route::Diff);
            return Ok(root);
        }
        let style = world
            .resource::<UiTheme>()
            .cloned()
            .unwrap_or_default()
            .typography(Typography::Code);
        let height = (style.size * style.line_height.unwrap_or(LINE)).ceil();
        let mut rows = Vec::new();
        let mut notes = Vec::new();
        for (n, line) in lines(&diff.before, &diff.after, diff.context)
            .into_iter()
            .enumerate()
        {
            let id = ItemId(n as u64 + 1);
            let marker = match line.op {
                None => DiffMarker::Header,
                Some(Op::Same) => DiffMarker::Unchanged,
                Some(Op::Removed) => DiffMarker::Removed,
                Some(Op::Added) => DiffMarker::Added,
            };
            if line.op.is_some() {
                notes.push(DiffAnnotation {
                    id,
                    old_line: line.old,
                    new_line: line.new,
                    spans: Vec::new(),
                });
            }
            rows.push(DiffRow {
                id,
                hunk: HunkId(line.hunk),
                text: line.text,
                marker,
                height,
            });
        }
        let mut props = DiffProps::new(diff.label);
        props.empty = diff.empty;
        let handle = DiffView::mount_annotated(world, parent, id, props, &rows, &notes)?;
        world.insert(handle.root, DiffState(made));
        self.routes.insert(handle.root, Route::Diff);
        Ok(handle.root)
    }

    /// Alt+Down and Alt+Up move a focused diff to its next and previous change.
    pub(crate) fn diff_keys(&self, world: &mut World) {
        let step = world.resource::<Input>().and_then(|input| {
            input.keys.iter().find_map(|key: &KeyEvent| {
                let alone = key.modifiers.alt && !key.modifiers.shift && !key.modifiers.command();
                match key.logical {
                    LogicalKey::Named(NamedKey::ArrowDown) if alone && !key.released => Some(1),
                    LogicalKey::Named(NamedKey::ArrowUp) if alone && !key.released => Some(-1),
                    _ => None,
                }
            })
        });
        let Some(step) = step else {
            return;
        };
        let Some(mut at) = world.resource::<Focus>().and_then(|f| f.entity) else {
            return;
        };
        let root = loop {
            if matches!(self.routes.get(&at), Some(Route::Diff)) {
                break at;
            }
            match world.get::<rndr_core::Parent>(at) {
                Some(parent) => at = parent.entity,
                None => return,
            }
        };
        let handle = DiffHandle { root };
        let _ = if step > 0 {
            handle.next_hunk(world)
        } else {
            handle.previous_hunk(world)
        };
    }
}

/// A line's height as a share of the code face's size, when the theme
/// gives none.
const LINE: f32 = 1.5;

/// Close a document the kit opened.
fn close(world: &mut World, doc: DocumentId) {
    if let Some(docs) = world.resource_mut::<SourceDocuments>() {
        docs.close(doc);
    }
}

/// Take an editor off screen and close its document.
pub(super) fn drop_editor(world: &mut World, root: Entity) {
    let Some(state) = world.get::<CodeState>(root).cloned() else {
        rndr_core::despawn(world, root);
        return;
    };
    let handle = EditorSurfaceHandle {
        root,
        editor: state.editor,
    };
    if handle.destroy(world).is_err() {
        let _ = rndr_core::editing::detach_source(world, state.editor);
        rndr_core::despawn(world, root);
    }
    close(world, state.doc);
}
