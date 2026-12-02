---
codemirror-rs: minor
$type: feat
---

Run change filters, transaction filters, and extenders on lossless UTF-16 transactions. Map typed effects with edits, preserve annotations, and support persistent marker ranges and positional word queries inside surrogate pairs. Use `..TransactionSpec::default()` for unused spec fields and `TransactionPlan::new` for a prepared plan. Add an `effects` list when constructing a per-range `RangeEdit`.
