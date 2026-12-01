---
codemirror-rs: patch
$type: fix
---

Keep a content CR and following stored LF separate when recovering an escaped CSS string. Preserve quote errors and the following declaration in the verified bounded case.
