---
codemirror-rs: patch
$type: fix
---

Use stored editor line boundaries in whole-document C++, Go, Java, Lezer grammar, Rust, WAST, XML, and YAML parsing. Keep content CR bytes and original byte ranges, and make published LR folding, language data, and parent selection accept valid endpoints after a content CR.
