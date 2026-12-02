---
codemirror-rs: patch
$type: fix
---

Treat a stream parser content chunk containing only LF as blank, as CodeMirror does. Keep its stored line geometry, and use the corresponding parser and indentation replay states.
