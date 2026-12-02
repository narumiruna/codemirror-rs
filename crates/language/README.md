# codemirror-language

This crate provides stream language adapters, highlighting, indentation contexts, syntax isolation marks, and a caller-driven parse service. Positions are UTF-8 byte offsets except in `utf16`. The crate does not load stock languages or choose a parser.

## Stream language lines

`StreamLanguage` treats LF, CRLF, and lone CR as line breaks. Highlight ranges and indentation positions use the original bytes. An indent callback can read the original text with `IndentContext::text()` and query logical lines with `IndentContext::line_at()`.

A query before the end of the document returns no indentation if it is more than 10,000 UTF-16 units into the first line, or more than 10,001 into a later line. The later-line limit accounts for CodeMirror's resume position one unit after a saved chunk. Native per-line checkpoints can still answer some queries for which CodeMirror's previous chunk is farther away.

An indentation query at the end of the document uses the saved final parse state if there is no indentation override. It does not replay the final line, even if tokenization stopped at the line limit.

## Published stream indentation

For an editor with a `StreamViewport` attachment, call `StreamViewportOutput::indentation(&state, position, options)` to query the mode at a UTF-8 byte position. The query uses only the published prefix in that state, including its end position. It does not start or advance the viewport worker. The host still drives publication.

- Replay starts from the previous saved parse chunk, or from the mode's initial state when there is no saved chunk. Replay uses the original byte positions, recorded lines, and the same 10,000-UTF-16-unit limit as standalone queries.
- The query returns `None` past published coverage, inside a UTF-8 scalar or a raw CRLF, or past the replay limit. At the coverage end, the indent callback can still inspect the current logical line in the document. Literal CRLF inside a stored line is content, not a raw break.
- The viewport attachment requires a `Send + Sync + 'static` mode state so editor snapshots can share saved chunks. Queries copy a saved state before replay. Edits, later publications, and detaching the worker do not change saved chunks in retained states.

The [pinned replay](tests/fixtures/stream_viewport_indentation.mjs) checks partial coverage, unread-tail edits, completed coverage, stored lines, simulated breaks, and overrides. The query does not install an editor-wide indent service or implement offscreen skips.

## Simulated indentation breaks

Like CodeMirror, `IndentContext::simulated_break()` returns no break at byte zero. Line queries still use the break at byte zero. Use `IndentContext::options()` to read the validated break position, including zero.

## Lossless indentation services

For a UTF-16 state, use `utf16::IndentContext` to inspect stored lines, simulate a break, and query columns with overrides. Install `utf16::INDENT_UNIT` for indentation style. Call `utf16::get_indentation` to run configured services in precedence order, or `get_indentation_with` to supply the syntax rule. Use `indent_range` for inclusive range edits. None of these calls advances the parser.

## Configured bracket pairs

Editor bracket matching uses UTF-16 positions in the configured pair string. A supplementary scalar takes two positions, so `😀<>` still pairs `<` with `>`. Matches use UTF-8 byte ranges. The editor cannot return a range for a surrogate half. As a native extension, two complete supplementary scalars can form a pair in a text scan or a syntax-node scan. The standalone `match_bracket` and `bracket_near` helpers still use scalar pairs.

## Highlight scopes

Use `LanguageId` for a language and its parser options. Give the key a crate-specific namespace, and use `with_variant` if options must have distinct scopes. Use `HighlightContext::with_root` for styles that match a root or its effective data facet. Root and facet scopes compare identities, not names or grammar terms.

The `codemirror_rs::language` module re-exports the generic services. `highlighting_for_native` still accepts `NativeLanguage`. To update a stock language scope:

- Replace `with_native_scope(language)` with `with_language_scope(language.highlight_id())`.
- Replace `with_wast_facet_scope(facet)` with `with_language_facet_scope(NativeLanguage::Wast.highlight_id(), facet)`.
- Replace `with_wast_node_type_scope(row)` with `with_language_node_type_scope(NativeLanguage::Wast.highlight_id(), row)`.
- `HighlightContext::language()` returns a `LanguageId`. Compare it with `language.highlight_id()` for a stock language.
