---
codemirror-rs: patch
$type: fix
---

Count stored Markdown line boundaries when evaluating an overlay's UTF-16 position cutoff. Keep content CR separate from the following stored LF when choosing indentation.
