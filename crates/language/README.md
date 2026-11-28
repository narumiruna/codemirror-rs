# codemirror-language

This crate provides stream language adapters, highlighting, indentation contexts, syntax isolation marks, and a caller-driven parse service. Positions are UTF-8 byte offsets. The crate does not load stock languages or choose a parser.

## Highlight scopes

Use `LanguageId` for a language and its parser options. Give the key a crate-specific namespace, and use `with_variant` if options must have distinct scopes. Use `HighlightContext::with_root` for styles that match a root or its effective data facet. Root and facet scopes compare identities, not names or grammar terms.

The `codemirror_rs::language` module re-exports the generic services. `highlighting_for_native` still accepts `NativeLanguage`. To update a stock language scope:

- Replace `with_native_scope(language)` with `with_language_scope(language.highlight_id())`.
- Replace `with_wast_facet_scope(facet)` with `with_language_facet_scope(NativeLanguage::Wast.highlight_id(), facet)`.
- Replace `with_wast_node_type_scope(row)` with `with_language_node_type_scope(NativeLanguage::Wast.highlight_id(), row)`.
- `HighlightContext::language()` returns a `LanguageId`. Compare it with `language.highlight_id()` for a stock language.
