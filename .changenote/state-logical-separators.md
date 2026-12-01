---
codemirror-rs: minor
$type: fix
---

Parse state input and string changes using the exact configured line separator. An unmatched LF or CRLF stays within its line, and a literal CR before a parsed break no longer adds an extra byte. State JSON, Search, and JSON parsing and diagnostics use the retained line boundaries.
