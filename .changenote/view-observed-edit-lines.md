---
codemirror-rs: patch
$type: fix
---

Accept observed edits at stored line bounds. Keep existing line boundaries when expanding edits across carets, and retain secondary selections in logical UTF-16 coordinates. New host input remains a raw string.
