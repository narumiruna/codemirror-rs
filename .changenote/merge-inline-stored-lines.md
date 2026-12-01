---
codemirror-rs: patch
$type: fix
---

Respect stored line endings when checking inline merge endpoints and the UTF-16 display budget. Keep content CR and LF distinct and return original byte ranges.
