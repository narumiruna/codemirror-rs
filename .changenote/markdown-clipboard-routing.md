---
codemirror-rs: patch
$type: fix
---

Run Markdown's URL-to-link paste handler in the standard clipboard planner before plain-text input filters. Respect the Markdown paste option and preserve a selected content CR before a stored LF without allowing edits inside raw CRLF breaks.
