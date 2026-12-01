---
codemirror-rs: patch
$type: fix
---

Keep content CR in SQL line comments and statement fold windows when it does not end a stored line. Preserve original byte positions and raw parsing behavior.
