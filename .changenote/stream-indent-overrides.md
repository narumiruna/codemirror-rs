---
codemirror-rs: patch
$type: fix
---

Use CodeMirror's saved start line for consecutive stream indentation overrides. Reset the origin after document edits and enforce the UTF-16 replay limit.
