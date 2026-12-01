---
codemirror-rs: patch
$type: fix
---

Match CodeMirror's Copy Line and Move Line insertion and selection rules for structured text. Parse the inserted text with the state separator and keep the raw and explicit host paths unchanged.
