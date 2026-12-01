//! Pages: separate canvases in one document.
//!
//! [`Scene::pages`](crate::Scene::pages) lists them in order, and each root
//! node names its page with [`Node::page`](crate::Node::page), `None`
//! meaning the first. A scene without pages is a board of one page, so
//! scenes written before pages existed read unchanged. Pages are added,
//! renamed, reordered and removed with
//! [`Operation::SetPages`](crate::Operation::SetPages); removing a page
//! removes what is on it in the same step.
use std::collections::BTreeSet;

use crate::schema::{Node, Page};

/// Pages a scene may have.
pub const MAX_PAGES: usize = 100;

/// The page `root` is on, by id. `None` when the scene has no pages.
pub fn page_of<'a>(pages: &'a [Page], root: &'a Node) -> Option<&'a str> {
    let first = pages.first()?;
    Some(root.page.as_deref().unwrap_or(&first.id))
}

/// Whether `root` is on `page`. `page` of `None` means the first page; in a
/// scene without pages every root is on it.
pub fn on_page(pages: &[Page], root: &Node, page: Option<&str>) -> bool {
    match (page_of(pages, root), page) {
        (None, _) => true,
        (Some(at), Some(page)) => at == page,
        (Some(at), None) => Some(at) == pages.first().map(|p| p.id.as_str()),
    }
}

/// The nodes on `page` (`None` for the first), with their descendants, in
/// paint order. In a scene without pages that is every node.
pub fn nodes_on(pages: &[Page], nodes: &[Node], page: Option<&str>) -> Vec<Node> {
    let roots = nodes
        .iter()
        .filter(|n| n.parent_id.is_none() && on_page(pages, n, page))
        .map(|n| n.id.as_str());
    let keep = crate::geometry::descendants(nodes, roots);
    nodes
        .iter()
        .filter(|n| keep.contains(&n.id))
        .cloned()
        .collect()
}

/// Ids of the nodes on pages in `removed`, with their descendants, as they
/// stand under `pages`.
pub(crate) fn nodes_on_removed(
    pages: &[Page],
    nodes: &[Node],
    removed: &BTreeSet<&str>,
) -> BTreeSet<String> {
    let roots = nodes
        .iter()
        .filter(|n| n.parent_id.is_none())
        .filter(|n| page_of(pages, n).is_some_and(|p| removed.contains(p)))
        .map(|n| n.id.as_str());
    crate::geometry::descendants(nodes, roots)
}
