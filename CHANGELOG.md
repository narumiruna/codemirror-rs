## 0.5.0

### Minor Changes

- Deliver host measurements and alignment transactions to paired merge listeners even when a pane filters out its chunk initializer.

- Improve CodeMirror migration parity for parser recovery, incremental parsing, selection mapping, history, regular expressions, stream modes, and native editor interactions. Preserve identity for shared state fields and report strict parse errors from JavaScript fences in Markdown.

### Patch Changes

- Route stock key bindings in the native editor without a completion overlay. Recognize F1 through F24 and place completion info using the space inside the editor.

## 0.4.1

### Patch Changes

- Align Rust continuation lines and closing delimiters to the first nonempty child when a configured delimiter rule starts at a missing token.

## 0.4.0

### Minor Changes

- Expand pinned CodeMirror parity for exact UTF-16 state and history, display and editor services, language parsing and mounts, completion, diagnostics, merge, search, stream modes, and LSP. Add differential fixtures and native editor checks. The migration report distinguishes tested behavior from fully ported packages.

## 0.3.0

### Minor Changes

- Expand native CodeMirror parity with lossless UTF-16 editor services, incremental parser publication, and pinned upstream replays. Preserve exact text units through completion, lint, merge, and LSP operations, and verify the standalone crate with its exported highlight macro.

## 0.2.0

### Minor Changes

- Preserve explicit `Text` line boundaries in change sets, state edits, and undo and redo. The UTF-16 change-set codec preserves LF and CR inside a line. Collaboration receipts reject replacements that change line boundaries without changing bytes.

- Add an opt-in UTF-16 history field codec that preserves explicit inserted line boundaries and selection positions when restoring undo and redo. Deferred history mappings and raw CRLF endings are not supported by this codec. The UTF-8 byte codec is unchanged.

- Plan actions from unfiltered lint gutter tooltips. Use the original diagnostic's live body marker range, and ignore stale buttons or an immediate duplicate event.

- Filter body and gutter tooltip lists without losing live diagnostic identities. Run actions for retained handles, including a diagnostic from another line, while keeping equal copies and value-only filters display-only.

- Add lossless line and block comments, measured line boundary commands, and tracked snippet field navigation. Honor configured Go delimiter metadata for implicit indentation and stop XML top-level schema suggestions at the host boundary of a closed Markdown fence.

- Add lossless indentation services, syntax-aware indentation command plans, and opt-in bracket pairing. Preserve stored-line coordinates in LSP workspace mapping and C++ folds, styles, and viewport quote decisions.

- Add lossless next-occurrence selection, selection-match configuration and marks, and Go to line reveal plans. Query indentation from published stream viewport checkpoints, plan layout for empty snippet markers, and plan LSP jumps for newly displayed, host-authorized editors.

- Retain lossless Search queries, plan panel state and commands, and calculate viewport marks. Add logical UTF-16 subword movement and corrections for the editor's vertical scroll anchor. Improve Liquid indentation and Pug JavaScript declaration boundaries.

- Add lossless UTF-16 commands to select, copy, delete, split, and indent stored lines. Add newline insertion with optional retained indentation and Tab insertion. Line deletion takes downward movement from the host's starting layout. Add lossless Search form state and per-view Merge deletion gap expansion. Match the tab-expanded UTF-16 indentation anchors in legacy Erlang.

- Extend native CodeMirror parity:
  
  - Resolve transaction specifications returned by filters and rebase mixed collaboration histories.
  - Add geometry-aware group deletion, projected Toggle Fold, and text-drop planning.
  - Improve UTF-16 merge alignment and add full-chunk scroll targets, paint plans, and measured alignment.
  - Add One Dark match paint overrides and Diagnostics panel keyboard planning.
  - Match scoped search modifiers, folded Unicode set operators, stream-language and indentation lookahead limits, incomplete HTML raw tags, and configured JSON lint line handling.
  - Add XML and YAML isolation marks, standalone XML and Markdown services, and configurable XML parsers for synchronous, Markdown, viewport, and YAML front matter use.
  - Match collaboration receipt hooks, LSP jumps to open targets, independent dark appearance, autocomplete retry delays, and preset commit characters and history policy.
  - Count UTF-16 units in legacy Simple Mode regexes without `u`.
  - Add a vertical cursor planner, preserve CSS declarations with stray closing delimiters, and honor editor line separators in search replacements.
  - Preserve stock facet values across equivalent reconfiguration, honor default JSON bracket properties, and improve HTML folds across Jinja and Liquid gaps.
  - Support strict JSON and WAST viewport jobs, scoped search case modifiers and output separators, Diagnostics panel marks, CRLF merge chunk grouping, and Python missing-value recovery.
  - Use logical context windows in merge sessions, project Go to line, improve Go recovery services and Rust bracket and indent queries, allow configured YAML root data and isolation, preserve SQL completion after CR line breaks, and keep SQL statements intact during bounded group recovery.
  - Let native language loads retry after a factory or future panics without invalidating the previous support.
  - Add configured YAML styles and syntax services, Markdown block folds, and bounded YAML viewport jobs.
  - Improve PHP, Vue, Angular, Sass, and XML recovery and retry invalid late completion replies without interrupting other providers.
  - Set default timestamps on collaboration receipts and match RangeSet span counts at the first point.
  - Support scoped regex flags with bounded assertions, backreferences, and mixed-case word boundaries.
  - Keep the Diagnostics panel's mapped row order, retain completion activation across a late empty reply, and suppress small tooltip position changes.
  - Keep retained merge chunks separate from chunks rebuilt in another diff window.
  - Resolve stock and host view colors for One Dark's native roles.
  - Add configured style rules for Rust, Go, C++, and Java, Go isolation marks and Markdown mounts, and caller-driven Rust and Go viewport parsing.
  - Use UTF-16 lookahead widths for Scheme continuation indentation.
  - Add C++ and Java viewport parsing and configured Markdown mounts.
  - Match initial signed text cursor skips, multiline editor search, split diagnostic selection, and caret association after typed replacements.
  - Add configured C++ and Java indentation, Java fold and bracket properties, and deferred catalog loading for Markdown fences.
  - Improve character transposition, permit checked collaboration client-ID handoff, and match Pug attribute scanning after `import.meta`.
  - Add typed Go editor services and linked snippet field selection by host hit position. Improve XML schema completion and SQL completion after a stray closer in a qualified table name.
  - Preserve mapped partial ranges when editing unified merge documents, and remove touched collapse ranges by shared start.
  - Add native pointer selection planning and match rectangular selection columns with the pinned cluster rules.
  - Preserve grouped undo and redo replacement ranges, honor logical breaks in line-by-line regex search, recover missing Less subscript closers, and plan the LSP rename prompt.
  - Match diagnostic navigation after mapped edits, and anchor single-break merge changes past a shared blank line where safe.
  - Improve bounded CSS and Jinja recovery, map script folds across Jinja and Liquid gaps, and retain invalid mixed coalescing expressions in Pug attribute values.
  - Add bare Angular and Vue attachments, retain Angular base dialect options, and recover empty quoted script mounts.
  - Bind state-created changes to their document length, timestamp Collab origins, preserve running providers on completion restart, and use logical lines for Python folds and indentation.
  - Match initial signed skips in ranged line cursors and leave a stray equals in HTML and Vue content when an attribute has no value.
  - Add geometry-aware Delete Line and tooltip surface colors, and improve GFM bracketed URLs and Pug attributes with invalid `break` statements.
  - Resolve timestamps for state transaction spec batches before hooks and let configured HTML bases carry completion schemas.
  - Retain view gutter spacers across updates, resume pending completion providers, match raw CRLF anchors with bounded regexes, and match GFM delimiter whitespace.
  - Install configurable Jinja and Liquid completion and bare language extensions. Validate JavaScript jump targets in Pug and reject stale LSP hover after edits that cancel each other.
  - Keep PHP parser configuration and custom HTML routes across edits, and supply timestamps before installed Collab hooks.
  - Match mixed line endings in literal editor search, keep lint gutter tooltips through allowed updates, and enforce the pinned large-diff deadline checks. Recover Less subscripts missing `]` before `)`.
  - Wrap configured C++, Go, and Java bodies after YAML front matter. Preserve selection metadata when copying lines.
  - Wrap configured Rust bodies, route Rust quote input through front matter, preserve protected seams, and separate View viewport flags. Keep final HTML attribute values after a stray `<` and use pinned word clusters for LSP completion fallback ranges.
  - Resolve tooltip frames, arrow edges, and selected completion colors for light, dark, and One Dark appearance.
  - Keep rebase effect mapping aligned with wire deletion sections, recover crossed SQL closers, handle Unicode Markdown list continuations, and keep shared leading breaks outside merge chunks.
  - Resume completed permissive Lezer viewport work from one verified prefix after a late edit. Preserve CR in explicit-LF Search announcements and align Groovy delimiters in UTF-16.
  - Retain live Go, C++, Java, and Rust viewport work after unread-tail edits. Compare logical completion ranges, preserve shared breaks inside Merge chunks, and use exact CR and CRLF in Lint line queries.
  - Support ASCII and ASCII hex-digit properties in bounded Search expressions. Keep live YAML viewport work across unread-tail edits, preserve the pointer drag goal column, and align legacy R delimiters in UTF-16.
  - Keep live XML viewport parsing across edits in the unread tail. Allow read-only Basic Setup completion browsing without applying edits.
  - Use the editor line policy for YAML mounts. Match configured brackets and ECL alignment in UTF-16, and omit empty plain signature documentation.
  - Preserve physical CR bytes in outer YAML front matter syntax with explicit LF, without exposing split CRLF selections. Use the wrapper line policy for Java bodies, match fixed completion list prefixes in UTF-16, and keep mapping geometry in accepted same-text transaction specs. Do not paint a shared blank line for an empty Merge span at its break.
  - Expand selection through tracked YAML front matter and mounted stream tokens. Keep diagnostic LF marks under explicit CR, align FCL blocks by UTF-16 columns, and preserve later tab widths when a joiner absorbs a tab.
  - Expand Basic Setup selection through standalone program, stylesheet, template, and stream syntax. Preserve CR in the Find seed under explicit LF and respect legacy ASCII identity escapes in bounded stream regex classes.
  - Expand selection through Markdown template mounts. Match reverse text cursor rewind limits, fall back to the LSP completion label for empty `insertText`, and expose the Diagnostics active-range color.
  - Expand selection through mounted LR, stylesheet, and program syntax, including nested HTML scripts and styles, and then through enclosing Markdown nodes. Match Jinja2 line-statement continuation keyword columns, preserve logical CRLF in short uniform Merge chunk searches, and handle split scalars in bounded multiline Find Previous. Preserve scroll snapshots through empty mappings, honor explicit CR when dismissing Lint tooltips, and use UTF-16 for completion cutoff comparisons during Backspace.
  - Preserve explicit-LF comment ranges in mounted WAST, prepare standalone Collab receipt replacements before later hooks, accept a null LSP hover range as a point, and align legacy D delimiters in UTF-16 columns.
  - Preserve syntax content CR before explicit LF in WAST, bind standalone local Collab filter replacements before later hooks, preserve CRLF at the block-uncomment scan limit, and project light and dark snippet field fill.
  - Map stylesheet folds and in-segment indentation in quoted and list-nested Markdown. Use the pinned seek when rebuilding range-set layers and skip split scalars at linewise reverse regex window starts.
  - Route installed stylesheet completion sources to the active Markdown or YAML mount without replacing its parser. Match explicit-CR diagnostic navigation and tab-expanded Swift delimiter indentation after supplementary characters. Preserve unmoved scroll targets until the view clips them.
  - Map stock stylesheet services through contiguous Markdown fences and YAML bodies. Decline bracket-pair deletion in read-only state, retain covered merge collapse ranges without rendering extra rows, and queue explicit LSP flushes in order during initialization.
  - Match stock CSS, Sass, and SCSS editor line policy and recover one projected CSS string in an otherwise valid sheet. Fold stock JSON fences, match bounded regex right margins, and handle ASCII decimal escapes in short legacy stream classes.
  - Match stock Less editor line policy and repair one missing subscript bracket before a verified delimiter. Use published Lezer syntax for Enter, skip a split scalar at a linewise regex highlight's left margin, and use the first logical line for SQL statement folds.
  - Recognize Unicode escapes in Pug label definitions and jump targets during bounded syntax checks, without changing the original text.
  - Use CodeMirror character clusters for logical subword motion, and resolve projected selection handle paint from the editor or inherited host foreground.
  - Use host lines for Lezer grammar mounts and closer input. Resolve mounted quotes, seek RangeSet cursor endpoints by side, keep Lint marks on unmatched LF under explicit CRLF, and repair Markdown Setext continuation after references.
  - Use the editor line policy and published Lezer grammar services in viewport parsing. Retain verified unread-tail work, honor logical lines for word completion, scope unified Merge reject proposals, and leave supplementary Shell prefixes unstyled.
  - Resolve configured completion lists and callbacks in language-data order. Preserve explicit Auto Indent replacements in history, exclude split scalars at literal Find highlight margins, and match finite side bounds in `RangeSet::between`.
  - Query stock legacy completion lists from native snapshots and follow the host line policy for mounted stream parsers. Resolve the drop cursor color separately from the caret and end quoted Markdown reference blocks before unprefixed prose.
  - Close XML tags from bounded viewport input and scope schema completion and auto-close to XML front matter bodies. Match omitted default data rows for stock stream descriptions and One Dark shared-style fallback priority.
  - Use the host line policy for mounted XML and offer registered schema completion from published XML viewport syntax. Mirror stock completion ranges at other carets in UTF-16. Keep raw Lint panel key codes separate from editor aliases and recognize StreamParser backspace range endpoints in `v` classes. Recover bare Markdown reference destinations with unmatched opening parentheses.
  - Use the editor line policy for XML attachments and closing-tag indentation. Match caret affinity for raw selection replacement, UTF-16 delimiter columns in C-like legacy modes, View match cache updates, and One Dark focused selection fill.
  - Use the host line policy for mounted Rust syntax and input indentation, and retain the one-shot explicit completion delay until its timer fires. Keep identical transposes in undo history, preserve the Merge display alignment budget, and respect split UTF-16 pairs at literal reverse search boundaries.
  - Use published Rust syntax for editor queries, quote input, and bidi marks. Match explicit Rust line policy and stock input indentation. Keep next-line titles on duplicate Markdown references and legacy case folding in StreamParser classes with escaped punctuation. Retain unchanged lint snapshots and invalidate pending LSP signatures on explicit selection updates.
  - Match the Go editor line policy in top-level and mounted syntax and stock input indentation. Plan Go bidi marks from published trees, use tab-expanded UTF-16 columns for legacy SQL delimiters, and clip View bidi isolation marks to the effective editor line.
  - Use the host line policy for mounted C++ syntax. Preserve caret affinity after plain newline and caret-only tab insertion. Preserve completion timers when ordered providers are unchanged. Support bounded named backreferences to earlier closed groups from inside captures. Use logical UTF-16 units for the Merge chunk coarse-matching floor.
  - Match the editor line policy and input indentation in C and C++. Plan bidi marks from published C++ syntax. Match case-folded negated property classes in bounded StreamParser `v` patterns. Keep tag-only Markdown HTML blocks across blank quoted lines, ignore stale mappings for unused LSP jump results, and prefer layout-independent keys in the lint panel.
  - Match explicit editor line policy in top-level YAML, exact upper-bound skips in reverse text cursors, Common Lisp and Clojure indentation columns, canonical modifier handling in scoped key sequences, and historical collaboration wire offsets from retained origin revisions.
  - Use published YAML trees for indentation, folds, brackets, and isolation marks. Preserve snippet text on selection undo, use CodeMirror clusters in logical group deletion, respect literal search wrap limits that split a UTF-16 surrogate pair, and preserve inner line edit ranges in Merge chunks.
  - Use published XML trees for indentation, folding, bracket feedback, and bidi marks. Keep quoted Markdown HTML blocks across blank quote lines, restart lint delays on translation changes, match StreamParser Unicode set complement folding, and retain still-open LSP references.
  - Use published Go syntax for viewport editor services. Fix empty State events, legacy XML and HTML indentation columns, and pointer auto-scroll with crossed overlays. Expose confirmed Collab text for authority coordinates.
  - Use published C++ viewport syntax for indentation, folds, matching brackets, and quote input. Fix snippet line projection, YAML flow base indentation, terminal Merge collapse reset, and bounded references inside regex captures.
  - Split Java delimiter gaps in whole-document attachments and configured fences. Report accepted focus annotations, correct CoffeeScript UTF-16 indentation, timestamp standalone Collab replacements before publication, and replay queued LSP document lifecycle events after initialization.
  - Expand parent selections from supported synchronous and published LR syntax. Preserve lint decoration identity, deletion caret association, and quoted blank-code line boundaries, and handle literal range hyphens next to legacy regex class escapes.
  - Use published Java viewport syntax for quote input and bidi marks, honor configured XML delimiter indentation, restart pending autocomplete timers on publication, apply pane-local Merge expansion effects, and bind protected edits to their start length.
  - Read Java viewport indentation, folds, and bracket feedback from published syntax, and preserve the host line policy in Java fences. Add block wrapper ranges, align selection search with configured separators, and let late LSP rename replies skip inactive targets.
  - Apply the configured line policy to Java viewport jobs, correct YAML and legacy Python alignment, count CRLF as one unit at Merge chunk scan cutoffs, and reject altered Collab receipt bytes before state callbacks.
  - Resolve the stock fold widget frame, plan the first composition notification, route typed Java indentation through the snapshot's line policy, recover overlapping block comments, and fold raw HTML in standalone Markdown.
  - Fix legacy regex letter casing, literal Search line projection, Java separator policy in synchronous parsing, LSP signature anchor mapping, and installed Collab draft scope before hooks.
  - Project stock diagnostic marks and point widgets, honor editor line policy in YAML front matter services, count CRLF as one unit for Merge chunk word expansion, and cap positive reverse Text cursor skips.
  - Map LSP reference previews and activation through local edits, remember tooltip height across restrictions, recover Rust generic struct fields after a missing `>`, and keep UTF-16 Simple Mode dedent positions.
  - Retain view gutter spacers in both setup presets, requery word completion after punctuation, retain line-comment caret metadata, and preserve mounted XML auto-close and multiline Markdown reference ranges.
  - Register LSP hover timing and edit dismissal. Retain initial-only gutter spacers and idle Collab snapshots, report grouped State changes, and recover missing Sass declaration operands.
  - Scope Merge reverts and History replay proposals before hooks. Add direct regex candidate filtering, preserve Python headers on an empty dedented suite, and use UTF-16 indentation columns for SPARQL and Turtle.
  - Lock hover after diagnostic navigation, honor JSON selection restore and XML output policies, reuse LSP snippets, and count logical gaps in Merge chunks.
  - Expose completion popup rows and stock pointer picks, retain filtered lint identities, scope Collab group receipts, and match Sass missing operands and editor focus outlines.
  - Match Search surrogate properties, narrowed JSON folds, configurable catalog stream data, and stock View tooltip arrow lifetimes.
  - Align projected word boundaries and the simulated-break getter, honor LSP completion validity, and resolve stock button, tooltip section, and special-character paint.
  - Observe event-only autocomplete activity, isolate mounted YAML, align lint tooltip dismissal with explicit LF, and map collapsed Merge peers at empty chunks.
  - Resolve stock bracket paint, preserve top-level Markdown quote list structure and Cypher columns, and scope history callbacks to the source length.
  - Route Find field navigation, scope installed Collab publication, fix bounded duplicate-name references and Vue mounted folds, and route decoded LSP notifications.
  - Resolve stock Find fills, preserve explicit Lezer lines, fix backward subword extension, and retain mixed-ending Merge revert anchors.
  - Retain typed closer history, route View Tab focus, retain cumulative lint identities, preserve partial Merge collapses, and honor configured C++ closers.
  - Plan LSP window notifications, preserve unset Search capture slots, recover one missing Python `else` colon, and apply editor line policy to catalog streams.
  - Resolve stock text-field colors, preserve inner Vue expression folds, scope local Collab changes, and rank completion with the state's separators.
  - Plan selection-only native observations, resolve active-line colors, preserve legacy regex control classes, and recover qualified SQL names.
  - Respect effective Find overlay paint, preserve tabbed Markdown list ranges, skip lint reruns when batched edits cancel, and bind undo inverses to the edited length.
  - Drop blocked carets on line move, support stateful ECMAScript filename patterns, measure stock XML indentation on logical lines, and resolve One Dark selection and fold placeholder paint.
  - Expand selections through mounted WAST, resolve tooltip border edges, align legacy Go and PHP HTML indentation, and normalize LSP completion display fields.
  - Retain unread WAST viewport work, honor configured Java indentation delimiters, protect peer receipt policy, match case-insensitive negated Search properties, and plan pointer-drag scroll ticks.
  - Preserve mounted WAST line policy, map later sequential effects, retry pending completion after programmatic edits, plan large Merge deletion expansion, and recover missing Python loop colons.
  - Use published WAST for parent selection, Enter, and isolation; measure plain bracket motion in UTF-16 units, support custom Search cursor normalization, and recover stray HTML punctuation and missing Go selector fields.
  - Use published WAST for folds, bracket feedback and quote input; scope per-range State changes, plan LSP snippets and measured line-boundary moves, and recover SCSS value groups before `}`.
  - Honor WAST viewport line policy and published indentation, map Merge spacers, correct Diagnostics row clicks and PHP overlay folds, and route XML schema completion in Markdown.
  - Plan YAML header and JSON body isolation together, recover missing Python class colons, reset removed tooltip placements, scope empty Collab receipts, and preserve CMake token boundaries after supplementary characters.
  - Honor configured JSON Enter gaps, parse stock completion text with the editor separator, preserve literal CR in synchronous WAST, and improve legacy stream classes and disjoint regex capture names.
  - Expand selection through Markdown and mounted JSON, retain phrase facet identity, recover malformed HTML ancestor closes, resolve stock panel group paint, and plan host-driven LSP diagnostics sync timers.
  - Use mounted JSON quote syntax and Markdown quote-gap continuation; preserve selection replay replacements, rectangular drag line projections, and configured Rust delimiter indentation.
  - Retain recovering JSON parser work after unread-tail edits, preserve logical regex breaks with explicit separators, and correct script indentation, shared-start Merge pruning, and Collab grouped origins.
  - Retain unread-tail strict JSON parser work, sample custom line-number spacers on view updates, use completion labels for empty stock apply strings, and improve Python parameter and legacy Haskell literal recovery.
  - Preserve line policy in fenced JSON, correct crossed RangeSet point traversal and tab-nested fence endings, plan reused LSP completion edits, and expose plaintext unified Merge deletion rows.
  - Expand JSON selections and plan published bidi marks, enforce Collab update scope, preserve provider lifetime on Close Completion, bound stream indentation replay, and recover missing Angular attribute values.
  - Use JSON viewport syntax in Basic Setup indentation, match logical character movement, handle ECMAScript capture names, validate Collab outbound bases, and recover missing Python keyword values.
  - Preserve the YAML-mounted JSON line policy and quote geometry, bind resolved State specs to source length, retain Merge batch collapse boundaries, route deferred Go fence data, and reset View tooltip layout on reinstall.
  - Use published JSON syntax for folds, brackets, and quote input, align Markdown inline HTML whitespace, expose stock LSP completion validity, resolve gutter colors and separators, and preserve Pug attribute boundaries for invalid optional chains.
  - Use published JSON viewport syntax for indentation, preserve State protection boundaries, apply pinned character deletion clusters, retain explicit-LF lint marks through edits, and recover complete HTML and Vue attribute values after one stray `=`.
  - Preserve explicit JSON line policy in synchronous syntax, fix regex whole-word clusters, consume multi-unit bracket markers after a skip, retain new local Collab edits from replaced echo-only receipts, and recover one missing CSS binary operand.
  - Handle routed undo and redo input in both setups, map LSP signature anchors per accepted step, share identical Merge collapse rows, preserve indented quote continuations, and use saved stream state for EOF indentation.
  - Report measured view geometry, keep manual autocomplete choices when providers reuse their options, bind rejected changes to their source length, and recover one stray SQL qualifier opener, and preserve Pug attribute boundaries for invalid regular-expression flags.
  - Plan measured Merge revert controls, honor WAST delimiter indent fallback, skip empty optional Search iterations under existing limits, and validate Collab echoes before effect mapping.
  - Batch sequential view transactions atomically and expose per-step snapshots, including timestamped undo and redo. Code that constructs `ViewUpdate` directly must supply `transactions` (use `&[]` for reports without steps).
  - Join filtered State insertion sections, use logical lines for fold commands, match angle autolink whitespace, and restrict automatic LSP trigger characters to one UTF-16 unit.
  - Adapt legacy key codes and route host observers and handlers in precedence order. Keep configured plugin instances in that event order across changes, route stock Python quote syntax to Basic Setup, mark changed terminal empty lines in Merge, preserve grouped Collab origin times, and move visual selection endpoints from the correct edge.
  - Preserve exact-zero Search capture slots, restart resolved Lint sources, reject invalid Pug exponent bases, and retain Python members after a missing name.
  - Support valid negated Unicode sets with emoji string-property operands and choose the eligible HTML opening tag when folding.
  - Map effects for empty State protection, correct unmeasured completion page motion, and join adjacent Merge edits before context checks.
  - Plan ordinary host-detected input at atomic edges and across selections. Retain configured LSP word boundaries, recover terminal YAML flow folds, use logical StreamLanguage lines, and extend backward from undirectional selections.
  - Project measured panel margins, reset scroll padding on reinstall, and preserve logical linewise clipboard behavior in raw snapshots.
  - Map extender effects, recover SQL qualified names after one unknown scalar, and match explicit Merge collapse resets.
  - Project tab-width fallback widgets for hosts without native tab stops.
  - Fix bounded repeated Search captures, default completion reranking, Markdown Backspace on Unicode continuations, and PHP parser attachment identity.
  - Plan host-detected composition edits and preserve local effect sharing when a standalone Collab receipt is replaced with metadata. Detect duplicate JavaScript labels in Pug, retain Python function bodies after a missing header colon, and use logical line geometry for bare Lint.
  - Add literal Search candidate predicates, keep eligible pointer acceptance in disabled completion, and recover a missing Python call operand.
  - Keep duplicate Markdown reference definitions in verified single-line gaps. Rebuild match decorations when viewport ranges join or split.
  - Retain custom HTML routes and tag-input policy in five editor attachments. Recover a missing Sass or SCSS map closer, run gutter line callbacks in row order, timestamp standalone Collab edits before hooks, and match Unicode line anchors in bounded regex search.
  - Honor Java isolation overrides, recover stray delimiters in final HTML raw-tag attributes, and retain state range cursor exhaustion and LSP signature anchors.

- Plan lossless character deletion, reverse literal navigation, bulk literal search, and bounded regex navigation and replacement. Configure depth and grouping for lossless history. Apply positional word rules and custom match tests to the normalized literal cursor. Match Python syntax ranges, bracket marks, and folds in quoted Markdown fences. Match tab-expanded UTF-16 delimiter indentation in the HDL stream modes, and expose One Dark's stock empty-snippet marker style to native hosts.

- Add opt-in CodeMirror ID-only collaboration echo matching and state accessors, lossless line movement, and bounded completion popup render plans. Match configured YAML flow indentation when a line in a multiline scalar starts with a closer.

- Retain UTF-16 collaboration origin states and historical queues. Support bounded non-word boundary searches at surrogate interiors, completion restarts after composition, retained Merge chunk change identity, and standalone Python recovery for an empty subscript.

- Match CodeMirror's default single selection in bare editors and Minimal Setup. To keep multiple selection ranges, install `ALLOW_MULTIPLE_SELECTIONS.of(true)` before you create or restore the state, or use Basic Setup for later selections. Tag auto-close keeps the caller's configured selection policy when planning an edit.

- Parse state input and string changes using the exact configured line separator. An unmatched LF or CRLF stays within its line, and a literal CR before a parsed break no longer adds an extra byte. State JSON, Search, and JSON parsing and diagnostics use the retained line boundaries.

- Reuse StreamLanguage checkpoints before an open prefix end when widening coverage or editing the unread tail. Replay the final chunk with the pinned 25-unit margin and rebuild if original bytes or line boundaries no longer match.

- Stage and publish StreamLanguage highlight prefixes in a native editor view. Finish the line that crosses a parsing cutoff and reuse the live mode state when coverage grows.

- Make `Text::from_lines` preserve each supplied entry as one logical line. Embedded LF and CR remain content through text-to-text splices. Text equality accounts for logical line boundaries. `Text::new` still indexes raw LF and CRLF endings.

- Share typed effects and map selection and history through lossless collaboration receipts. Install collaboration in unit editor state and rebase over full or described authority history. Replace or append flat unit state settings through transaction effects. Match block hit testing, indentation in quoted Python fences, and LSP completion insertion separators at acceptance time.

- Reconfigure lossless collaboration IDs and shared effects without dropping pending edits. Add logical UTF-16 transpose, Diagnostics panel presentation, HTML recovery for stray delimiters before nonfinal attribute values, and logical-unit fold cutoffs for published JSON viewport trees.

- Add lossless document and stored-line navigation, group and trailing-whitespace deletion, and translated deletion announcements. Match Diagnostics panel action routing. Recover a missing final CSS operand and preserve generic Rust structs with a missing closer in larger synchronous inputs.

- Install ordered UTF-16 extension groups, reconfigurable compartments, and typed facets. Add lossless group motion and custom normalization for literal search cursors. Preserve stored line breaks in snippets and retain catalog metadata in deferred Markdown stream fences.

- Allow UTF-16 fields to install dependent extensions and computed facets to depend on stock policies. Expand translation placeholders without losing UTF-16 units and emit translated literal and bounded regex Search announcements. Add headless LSP completion commit keys. Preserve lint ranges over content CR and LF and recover SQL alias completion after a tested dangling qualifier.

- Register typed fields and save named field values in lossless UTF-16 states. Dispatch accepted transactions through unit history, including inverted effects and marked selection replay. Honor read-only policy in unit deletion, replacement, and edit replay. Use UTF-16 tab columns and apply whole-word or custom match tests to literal and bounded regex commands. Preserve quoted Python input, recover verified Liquid expression prefixes, and keep byte-exact Merge alignment in short mixed-ending windows.

- Let hosts supply atomic ranges in lossless UTF-16 documents. Expand character, group, and line-boundary deletions when a target endpoint lands inside one of these ranges.

- Search lossless UTF-16 text with bounded regular expressions. Keep exact unit captures and use the pinned linewise and growing multiline windows. Reject unsupported patterns instead of changing their matches.

- Find CodeMirror cluster boundaries directly in lossless UTF-16. Preserve lone surrogates and positions inside pairs, using the pinned cluster rules and extender table.

- Accept and rebase lossless UTF-16 submissions in a versioned collaboration authority. Preserve isolated units and exact sections through stale retries and check acknowledgements before appending accepted updates.

- Add a text-only collaboration replica for lossless UTF-16 documents. Rebase pending edits and exchange change JSON without replacing surrogate halves or losing stored breaks.

- Add undo and redo for lossless UTF-16 editors. Preserve surrogate units and stored breaks in inverse edits, and lazily map both history branches after unrecorded edits.

- Add a lossless UTF-16 text and headless state path. Edit, compose, rebase, and invert changes at any code-unit position, including inside a surrogate pair. Keep existing byte APIs unchanged.

- Restore and export lossless UTF-16 edit history in the CodeMirror history field format. Keep exact sections, isolated surrogates, and deferred maps in both undo and redo branches.

- Undo and redo selection steps in lossless UTF-16 history. Fall back to text edits when a branch has no selection step at the top, and keep selection steps through deferred mappings and restoration.

- Query logical lines in lossless UTF-16 text by line number or code-unit position. Keep stored breaks distinct from content and share the returned line's text.

- Plan literal Find Next and Replace Next in lossless UTF-16 states. Preserve wrap, precise replacement, and the mapped selection and reveal target.

- Find and replace case-sensitive literal matches in lossless UTF-16 text without copying the scan range. Preserve precise unit ranges and skip imprecise replacement matches that end inside a surrogate pair.

- Move or extend selections by logical character clusters in lossless UTF-16 states. Keep CodeMirror's selection direction, association, and reveal decisions at stored breaks and surrogate interiors.

- Opt into normalized literal search and Replace All on lossless UTF-16 text. Apply NFKD and optional lowercasing while retaining isolated surrogates and exact source ranges.

- Protect ranges or reject all document edits in a UTF-16 transaction plan. Preserve exact accepted and denied geometry, distinguish touching boundaries, and map the explicit selection back over denied edits. Check terminal zero-width wire sections instead of advancing past an exhausted map. Retain zero-width unchanged sections as separators between change groups.

- Keep caret association, bidi level, goal column, and undirectional ranges in lossless UTF-16 selections. Apply CodeMirror's metadata rules when mapping, extending, merging, replacing, and restoring selections. Use the same equality rules for selection updates in UTF-16 history.

- Copy lossless UTF-16 document slices with configured or explicit output separators. Replace only stored breaks, keep literal CR and LF and surrogate halves, and stream state JSON text from shared storage.

- Retain a literal UTF-16 separator and multiple-selection policy in a lossless editor state. Parse raw insertions with those settings and preserve structured text. Plan independent edits or replacements across all active selections.

- Serialize lossless UTF-16 text, state, and change sections using CodeMirror's JSON forms. Preserve isolated surrogates as escapes and accept exact unit separators when restoring a state.

- Iterate over lossless UTF-16 text and ranges in both directions. Return shared line and break chunks, with signed skips and exact code-unit endpoints. Iterate by line number to include empty lines without their stored breaks.

- Opt into timed grouping for lossless UTF-16 history. Combine adjacent edits and composition continuations, respect isolation and selection grouping, and round-trip canceled edit groups.

- Run change filters, transaction filters, and extenders on lossless UTF-16 transactions. Map typed effects with edits, preserve annotations, and support persistent marker ranges and positional word queries inside surrogate pairs. Use `..TransactionSpec::default()` for unused spec fields and `TransactionPlan::new` for a prepared plan. Add an `effects` list when constructing a per-range `RangeEdit`.

- Resolve several lossless UTF-16 transaction specs into one edit. Combine sequential and original-document coordinates, map the winning selection, and preserve the host's scroll request.

- Read UTF-16 unit ranges directly from persistent text so a consumer can start inside a surrogate pair without copying the document.

### Patch Changes

- Keep stored line boundaries in completion insertions. Compare secondary selection ranges using configured line text and logical UTF-16 offsets rather than flat byte patterns.

- Keep CR content in completion prefixes on structured `Text`. Accept source query positions at a stored line end after a content CR, while still rejecting positions inside raw CRLF endings.

- Use unpadded lowercase base-36 strings for generated collaboration client IDs, as in CodeMirror. Explicit client IDs are unchanged.

- Match CodeMirror's Copy Line and Move Line insertion and selection rules for structured text. Parse the inserted text with the state separator and keep the raw and explicit host paths unchanged.

- Keep a content CR and following stored LF separate when recovering an escaped CSS string. Preserve quote errors and the following declaration in the verified bounded case.

- Use stored CSS line boundaries in editor parsing, bracket scans, and indentation. Preserve escaped CR in selectors and keep raw parser behavior unchanged.

- Export runtime deferred history mappings in the CodeMirror UTF-16 field. Preserve exact line and scalar widths in both branches without re-running transaction hooks. Keep byte history and UTF-16 import behavior unchanged.

- Restore lazy deferred history maps from the CodeMirror UTF-16 field. Keep unavailable deleted spans as logical widths, validate reachable edits, and refuse byte serialization when a native offset is unknown.

- Count a recorded raw CRLF ending as one unit in UTF-16 history JSON. Keep unchanged bytes on restore, use LF for restored insertions' logical breaks, and reject endpoints or joins that cannot be expressed in the upstream wire.

- Preserve split unchanged wire sections in deferred UTF-16 history entries, even when the old document contains spans with unknown bytes.

- Use stored line boundaries for JSON bracket matching and parent selection. Count a content CRLF pair as two UTF-16 units in a bracket scan, while still counting a raw CRLF ending as one.

- Use mounted JSON indentation at eligible quoted Markdown prefixes, segment edges, and gaps. Apply the same result when Enter inserts a line, including for an unfinished final segment.

- Use stored editor line boundaries in whole-document C++, Go, Java, Lezer grammar, Rust, WAST, XML, and YAML parsing. Keep content CR bytes and original byte ranges, and make published LR folding, language data, and parent selection accept valid endpoints after a content CR.

- Match CodeMirror's inside-out fold queries for Lezer grammar. Keep a valid inner fold when an ancestor starts before the query range.

- Use stored line boundaries for lint gutter grouping and tooltip dismissal in structured editor text. Keep existing behavior for raw documents.

- Plan actions for unfiltered lint body tooltips using live diagnostic identities and mapped ranges. Suppress paired press and click events on the same button.

- Accept positional language-data queries at stored line ends after a content CR. Preserve YAML facet lookup in standalone documents, Markdown mounts, and YAML frontmatter.

- Accept published LR highlight ranges ending or starting after content CR. Continue to reject positions inside a raw CRLF ending.

- Use stored line bounds for configured C++, Go, Java, Rust, WAST, and Lezer grammar bracket queries. Keep valid marked endpoints after content CR and continue to reject matches that split a raw CRLF ending.

- Use stored line boundaries for attached LSP completion requests, server edit ranges, and mapped edit plans. Preserve protocol line handling for raw and unattached documents.

- Read LSP push diagnostic ranges against the attached editor's recorded lines and map them through pending edits. Keep protocol line endings for raw and unattached documents.

- Use stored line coordinates for attached formatting and rename requests and replies. Parse insertions against the current editor's line separator. Keep the standalone text edit helper and raw protocol behavior unchanged.

- Use stored line boundaries for hover requests and returned tooltip ranges in attached editors with explicit text lines. Keep synchronized bytes and raw protocol position handling unchanged.

- Use stored line boundaries for attached LSP definition, declaration, implementation, and type definition requests and known targets. Keep protocol line endings for raw and unattached documents.

- Use stored line boundaries for attached LSP References requests, previews, and jumps. Keep the preview fixed and map the jump through later edits.

- Use recorded line boundaries for LSP signature help requests from attached editors with explicitly indexed text. Keep raw and unattached protocol coordinates unchanged.

- Use stored line coordinates for incremental LSP changes from attached editors with explicit text lines. Count draft length in logical UTF-16 units without changing the synchronized bytes or raw protocol behavior.

- Run Markdown's URL-to-link paste handler in the standard clipboard planner before plain-text input filters. Respect the Markdown paste option and preserve a selected content CR before a stored LF without allowing edits inside raw CRLF breaks.

- Count stored Markdown line boundaries when evaluating an overlay's UTF-16 position cutoff. Keep content CR separate from the following stored LF when choosing indentation.

- Route Enter and Backspace at a quoted JSON fence's opening prefix through the installed Markdown keymap before falling back to Basic Setup. Keep the mounted body and disabled-keymap defaults unchanged.

- Use stored line breaks for Markdown block parsing and incremental boundaries. Embedded CR and LF no longer create extra fences or HTML blocks in the tested cases. Inline syntax and mounted content keep the original bytes.

- Build and update Merge chunk bounds with recorded line boundaries. Keep content LF inside its stored line and preserve raw line endings.

- Respect stored line endings when checking inline merge endpoints and the UTF-16 display budget. Keep content CR and LF distinct and return original byte ranges.

- Count a recorded CRLF as one unit and content CRLF as two in Merge chunk display and search cutoffs. Keep raw-string diffs and override input bytes unchanged.

- Preserve stored line boundaries in Markdown code mounts, including segments split by quote prefixes. Keep YAML frontmatter wrapper and body ranges aligned when a content CR comes before a stored LF.

- Keep valid bracket match endpoints beside content CR and LF in mounted Markdown and YAML frontmatter syntax.

- Keep independent styles with equal One Dark rules at their own paint priority. A fallback shares priority with an active style only when both use the original One Dark definition.

- Use the mounted Python syntax tree when matching brackets after YAML frontmatter. Keep marked brackets, line policy, and matches in the host's original byte ranges.

- Preserve content CR in Python parser input and use recorded line bounds for Python editor queries. Keep original byte offsets and raw text handling.

- Support bounded Unicode property escapes in Search lookaround and capture patterns. Count the backend's interval lookup in the existing work budget and accept the ECMAScript WSpace alias.

- Keep exact replacement edits in Replace Next and Replace All for explicitly indexed text. Preserve existing behavior for raw editor states and text-only replacement.

- Find empty matches inside surrogate pairs in lossless UTF-16 search with bounded negative lookaround, even when the pattern has no `\B`.

- Keep content CR in SQL line comments and statement fold windows when it does not end a stored line. Preserve original byte positions and raw parsing behavior.

- Replay stream indentation from the preceding CodeMirror parse chunk for ordinary interior queries. Keep the UTF-16 scan limit and final EOF state.

- Use CodeMirror's saved start line for consecutive stream indentation overrides. Reset the origin after document edits and enforce the UTF-16 replay limit.

- Treat a stream parser content chunk containing only LF as blank, as CodeMirror does. Keep its stored line geometry, and use the corresponding parser and indentation replay states.

- Use stored `Text` line boundaries for stream language tokenization, indentation, and incremental checkpoints. Preserve CR and LF bytes inside lines without changing the policy for raw input.

- Keep parsed line boundaries for ordinary and distributed clipboard paste. Recognize a linewise copy containing a literal LF without turning that LF into a new line.

- Use stored line boundaries in composition start and edit planning. Map eligible secondary edits without rejecting content CR or LF positions as raw CRLF interiors.

- Accept observed edits at stored line bounds. Keep existing line boundaries when expanding edits across carets, and retain secondary selections in logical UTF-16 coordinates. New host input remains a raw string.

- Accept observed selection endpoints within line content, including between a content CR and LF, without accepting positions inside a raw CRLF ending.

- Use stored line boundaries for pointer clicks and atomic range jumps. Accept a caret between a content CR and a stored LF, and keep rejecting hits inside raw CRLF endings.

- Keep XML schema completion available at stored line ends after content CR. Count stored breaks and content CR separately when checking the text-content window.

- Use stored line bounds for XML and YAML bracket queries. Treat content CR as a valid custom delimiter without matching half of a raw CRLF ending.

## 0.1.5

### Patch Changes

- Publish codemirror-rs as one standalone package. Keep the components as private workspace crates for development.

## 0.1.4

### Patch Changes

- Publish codemirror-rs to crates.io automatically after Changenote verifies the merge of a version pull request.

## 0.1.3

### Patch Changes

- Publish codemirror-rs on demand from the Release workflow. Continue to prepare version pull requests with Changenote.

## 0.1.2

### Patch Changes

- Use crates.io Trusted Publishing for releases without a stored API token.

## 0.1.1

### Patch Changes

- Publish the workspace crates to crates.io when a Changenote release pull request merges.

## 0.1.0

### Minor Changes

- Split the editor into Rust crates for state, syntax, view, editor features, and bundled languages. Keep `codemirror-rs` as the full editor entry point. Import the language query traits for viewport and catalog methods, and use typed language IDs for highlight scopes.

- Rename the Rust library from `gpui_editor_codemirror` to `codemirror_rs`. Update Rust imports or use a dependency alias to keep the previous name. The crates.io package name stays `codemirror-rs`.

## 0.0.1

### Patch Changes

- Enable publishing of the codemirror-rs crate to crates.io and include its license notices in the package. Fix Clippy warnings on Rust 1.99 and 1.100.

