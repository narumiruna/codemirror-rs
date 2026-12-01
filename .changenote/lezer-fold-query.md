---
codemirror-rs: patch
$type: fix
---

Match CodeMirror's inside-out fold queries for Lezer grammar. Keep a valid inner fold when an ancestor starts before the query range.
