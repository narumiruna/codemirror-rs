# WAST and XML: stock export and fragment audit

**Scope.** The [archive replay](physical_fragment_chain.mjs) loads the SRI-pinned packages offline: `@codemirror/lang-wast` 6.0.2, `@codemirror/lang-xml` 6.1.0, `@lezer/common` 1.5.7 and `@lezer/lr` 1.4.13. It checks the complete export lists. The native API has Rust types and extension constructors. The tests compare identity where callers can observe it: option aliases, selections, parser handles and published syntax objects.

| Export | Native behavior and evidence |
| --- | --- |
| `wastLanguage` | Stock grammar, WAST keyword specialization, application indentation, application and block-comment folds, style rows, comment and bracket data. See `wast_language_handle`, `wast_utf16`, `wast_stock_viewport` and `wast_repeat_publication`. |
| `wast` | Support for the same stock language. The factory does not add a completion source or input handler. `wast_extension()` is the synchronous byte adapter; `language::wast::wast_extension_utf16()` installs the stock timed viewport without input handlers. `wast_repeat_publication.mjs` checks the factory's shared language identity. |
| `xmlLanguage` | Stock XML grammar, element context, indentation, folds, tag-name bracket handles and comment data. See `xml_language_handle`, `xml_recovery_sweep` and `xml_unit_schedule`. |
| `xml` | Stock language with a schema completion source and optional tag-closing handler. `xml_package_worker` checks that private parser work does not update the source's view of published syntax. |
| `completeFromSchema` | `xml_schema_source` supplies ordered element, attribute, value and text candidates from typed schema definitions. `xml_schema_utf16` and `xml_schema_frontmatter_utf16` cover replacement bounds, option identity, registration and mount boundaries. [Live schema callbacks](xml_schema_callbacks.mjs) check tag, attribute and value apply/info calls against edited direct XML, a Markdown fence and a YAML body. A quoted shared value retains the supplied option. An unquoted value gets a distinct option with a quoted label and the original metadata. The caller requests info for the selected option by identity; a foreign equal-label option does not invoke the callback. |
| `autoCloseTags` | Independent input handler for `>` and `/`. `xml_unit_input_route` checks the accepted default edit, the extra close-tag transaction and queries against incomplete published syntax. |

**Composition.** The [physical replay](physical_fragment_chain.jsonl) contains six publications for each combination of language and input (stock attachment or disjoint ranges). It maps edits with `TreeFragment.applyChanges` and adds each publication with `TreeFragment.addTree`. It edits a previously changed range before idle completion, then edits again after EOF. It compares named layout, error ranges, every physical term, extent and lookahead distance, and every pair of matching objects for every earlier tree. The identity comparison in Rust uses allocation addresses, not content hashes.

In the stock WAST EOF tree, three donor publications each have objects present in *no other* donor: respectively 3 Trees and 4 buffers, 2 and 2, and 1 and 2. In XML the counts are 11 and 9, 2 and 2, and 5 and 1. XML retains a shifted 1,401-unit lookahead, then changes the last unit of the closing name. The recovered disjoint tree changes from one error at 24,934 to errors at 24,934 and 24,941. The range controls reject a different selection of the same units and permit changes confined to an excluded span. The separate `xml_unit_schedule` Chromium capture has a warm tree end of 53,508 for coverage 49,842; the cold end is 49,843.

**Mounted edits.** The [mount oracle](wast_xml_mounts.mjs) parses both languages in a two-range Markdown blockquote fence and in a typed YAML frontmatter body. For each accepted edit, [the native replay](../wast_xml_mounts.rs) compares the following with separate warm and cold pin results:

- Every physical Tree and TreeBuffer in preorder: depth, term, local range, lookahead, and the complete buffer words. The fixture deduplicates equal word arrays, not object identities.
- Every old/new physical identity pair, absolute error ranges, a checksum of the named nodes and their packed flags, and the published language regions.

The edits include a short header shift, an interior change, a recovery fork and its repair. The WAST comment scan and XML closing-name scan both read more than 1,400 units ahead. Separate growing-input cases retain a standalone object from a donor shorter than the four-buffer-length threshold. A rejected strict edit reports the same absolute position with and without fragments. Static and resolved Markdown fences check the initial 3,000-unit cutoff. A resolver replay shifts the heading before idle. It compares the resulting 3,002-unit publication and warm EOF tree, including resolver counts. One private round does not publish the completed tree. The edit invalidates the pending ticket and leaves the retained state unchanged.

**Configured workers.** The [scroll replay](wast_xml_scroll.mjs) moves the viewport past the initial prefix, then appends invalid text after it. It runs the real package state and worker with a controlled clock. The source contains CRLF, BMP text and an astral character. In both byte and UTF-16 APIs, the edit publishes the visible prefix. The strict idle pass reports the error without changing that publication. A same-name recovering configuration publishes a new initial prefix, then the visible range, then EOF. Repair and strict restore repeat that sequence. [Native tests](../wast_xml_scroll.rs) compare the named and packed tree, physical layout and exact identities across each pair of publications. They also compare cold direct strict errors and private owned-job cutoffs. Byte trees use the original source; physical donor ranges use normalized UTF-16. The same WAST error is at unit 6,510 and byte 8,060. The XML error is at unit 7,135 and byte 8,685.

**Wall clock and private publication.** `wast_extension_utf16()` and `xml::utf16::xml_extension(...)` use a monotonic millisecond clock. The synchronous work targets 3,000 units on installation. A sample strictly past the 20 ms deadline closes the current parse at the observed position; equality does not expire it. On edits the target depends on mapped viewport and private coverage. `timed_viewport_extension_utf16(now_ms)` injects a clock into the same implementation. The older `stock_viewport_extension_utf16(edit_rounds)` is a deterministic **round-quota adapter**, not the package factory or a measurement of elapsed time.

The [transaction replay](wast_xml_timed_private.mjs) has 48 rows: both grammars, recovering and strict policies, 0/1/21 ms clock steps, and pending, two-caller handoff, staged and EOF work. It compares the coverage, tree extent and every named term and range by checksum. The recovering input contains a lone high surrogate followed by an astral scalar. Two callers work on one private context without dispatch. A selection before an edit cannot see a pending job as a new tree; the edit captures its donors before closing the old context. A subsequent selection from the retained state can see the closed tree. Removing a publication effect does not discard private progress or replace the original state's public tree.

The [crossing-token control](wast_xml_timed_cutoffs.mjs) distinguishes a successful stop at 3,000 from expiry at EOF after the same token. At 21 ms the public coverage and availability reach 4,202 for WAST and 4,200 for XML. The [XML bundle cutoff control](xml_package_worker.mjs) queries actual state creation rather than clamping `parsedPos` to the requested target. On the 26th live round the tree can report 3,051 units; letting the next advance finish the planned stop reports 3,000.

The [idle worker](lezer_idle_clock.mjs) runs with both timer APIs. The [four-language native replay](../lr_timed_host_clock.rs) uses the installed view plugins for WAST, XML, Go and Lezer. Pool exhaustion dispatches even behind the published frontier; reconfiguring the same worker does not replenish its pool. The [direct host control](wast_xml_timed_host.mjs) starts with a private 4,200-unit tree. A short wake yields without dispatching it. The next wake publishes EOF or reports the strict error (WAST 8,385; XML 5,167). The GPUI probe runs all four controls with measured geometry and actual timer delivery; two additional window runs verify the mounted Markdown path.

**Round and reuse controls.** The [WAST round replay](wast_byte_rounds.mjs) counts stock live advances separately from closing a reached cutoff. After staging 3,000, the next stage at 5,000 takes 2,427 live rounds. A leading unmatched `)` makes recovery observable: the warm winner retains exactly one repeat and its buffer. Replacing the entire donor keeps neither. An insertion before pending work maps the prior published fragment, not the private frontier. If the mapped gap contains no reusable object, a new parse targets the mapped coverage without a second initial stage. For XML, the live tail control changes an unread suffix after the previous fragment. A separate negative case extends the donor into the changed suffix: live rebind must fail and the attempted rebind must not change the old job.

**Measured host.** The [GPUI/X11 fence probe](../../../parity-tests/host-probes/x11/wast-xml/replay.sh) runs separately for WAST and XML. The window reports real row geometry. A private round does not publish. An edit before the timer fires invalidates the old ticket. The current wake publishes the pinned EOF tree. The retained state still has its original partial tree. The [parse-wake probe](../../../parity-tests/host-probes/x11/parse-wake/replay.sh) also compares WAST scroll, edit and detach against the Chromium capture. These tests check publication order and syntax, not frame rate or a fixed number of milliseconds.

**Reproduce.** Run from the repository root. `archives` below is the directory of SRI-verified package tarballs. `gpui_scratch` is the directory prepared by the [X11 host setup](../../../parity-tests/host-probes/x11/replay.sh).

```sh
fixtures=crates/languages/tests/fixtures
node "$fixtures/wast_xml_scroll.mjs" "$archives" | diff - "$fixtures/wast_xml_scroll.jsonl"
for case in wast_xml_timed_private wast_xml_timed_cutoffs wast_xml_timed_host; do
  node "$fixtures/$case.mjs" "$archives" | diff - "$fixtures/$case.jsonl"
done
node "$fixtures/lezer_idle_clock.mjs" "$archives" --wast | diff - "$fixtures/wast_xml_timed_wast_idle.jsonl"
node "$fixtures/lezer_idle_clock.mjs" "$archives" --xml | diff - "$fixtures/xml_idle_clock.jsonl"
cargo test --locked -p codemirror-languages --test wast_xml_timed_private --test wast_xml_timed_cutoffs \
  --test lr_timed_host_clock --test lezer_private_publication --test lezer_idle_clock
node "$fixtures/wast_byte_rounds.mjs" "$archives" | diff - "$fixtures/wast_byte_rounds.json"
cargo test --locked -p codemirror-languages --lib --test wast_xml_scroll --test physical_fragment_chain \
  --test wast_xml_mounts --test wast_cold_packing --test wast_stock_viewport --test xml_unit_schedule \
  --test xml_package_worker --test xml_schema_callbacks --test hosted_lr_workers
cargo test --locked -p codemirror-parity-tests --test wast_viewport_state --test wast_language_handle \
  --test xml_language_handle --test xml_mounted_service_sweep --test xml_unit_input_route
probe="$PWD/crates/parity-tests/host-probes/x11"
(cd "$gpui_scratch" && bash "$probe/wast-xml/replay.sh" && bash "$probe/parse-wake/replay.sh")
```

**WAST assessment.** Promote the scoped `wastLanguage` and `wast` exports. No residual mismatch was observed in these controls. A direct mixed EOF tree is not the installed Markdown prefix: the deep fence ends at 3,530 during initial coverage of 3,000 and at 6,033 at EOF. The separate deep-App adapter remains available.

**XML assessment.** Promote the scoped `xmlLanguage`, `xml`, `completeFromSchema` and `autoCloseTags` exports. No residual mismatch was observed in these controls. The callback tests compare native calls and option identity, not JavaScript VM behavior. The controls do not establish parity for arbitrary host rendering or scheduling delays.
