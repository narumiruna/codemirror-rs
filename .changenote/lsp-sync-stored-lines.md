---
codemirror-rs: patch
$type: fix
---

Use stored line coordinates for incremental LSP changes from attached editors with explicit text lines. Count draft length in logical UTF-16 units without changing the synchronized bytes or raw protocol behavior.
