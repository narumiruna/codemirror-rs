---
codemirror-rs: minor
$type: fix
---

Make `Text::from_lines` preserve each supplied entry as one logical line. Embedded LF and CR remain content through text-to-text splices. Text equality accounts for logical line boundaries. `Text::new` still indexes raw LF and CRLF endings.
