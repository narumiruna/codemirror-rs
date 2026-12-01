---
codemirror-rs: minor
$type: feat
---

Add an opt-in UTF-16 history field codec that preserves explicit inserted line boundaries and selection positions when restoring undo and redo. Deferred history mappings and raw CRLF endings are not supported by this codec. The UTF-8 byte codec is unchanged.
