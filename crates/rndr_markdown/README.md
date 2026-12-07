# rndr_markdown

A lossless Markdown concrete syntax tree for live editing. `parse` builds a
syntax tree that preserves the original source bytes, including delimiter
spelling, whitespace, line endings, and Liquid fences. `TypedView` exposes
structure without taking ownership of the source, and `Session` supports
editing it. This crate runs without a renderer or widget toolkit.

The editing API is still evolving in the 0.x series.
