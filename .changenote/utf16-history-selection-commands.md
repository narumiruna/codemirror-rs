---
codemirror-rs: minor
$type: feat
---

Undo and redo selection steps in lossless UTF-16 history. Fall back to text edits when a branch has no selection step at the top, and keep selection steps through deferred mappings and restoration.
