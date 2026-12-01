---
codemirror-rs: patch
$type: fix
---

Keep stored line boundaries in completion insertions. Compare secondary selection ranges using configured line text and logical UTF-16 offsets rather than flat byte patterns.
