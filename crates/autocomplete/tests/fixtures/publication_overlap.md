# Completion publication and native commit keys

Reference: `@codemirror/autocomplete` 6.20.4. Run the Promise and timer oracle from the repository root:

```sh
node crates/autocomplete/tests/fixtures/completion_sync_time_utf16.mjs target/cm-reference/archives
cargo test --locked -p codemirror-autocomplete --test completion_deferred_utf16 --test publication_overlap
```

`completion_sync_time_utf16.tsv` records the source calls, aborts, earliest live deadlines, public rows and status. Times are milliseconds on a controlled clock, not measurements. In `reset-overlap`, a selection change aborts a buffered reply and an unsettled request. New queries start at 103. The first new reply arrives at 104 and publishes at the **old** deadline of 251, not at 304. In `disabled-overlap`, refreshing a disabled list installs another timeout without canceling the previous callback. The last reply at 400 publishes early. The earlier callback still publishes a result from the next batch at 560.

A partial publication counts as one update on the other providers. A close command also counts. The limit requires **more than 50 updates and more than 1,000 ms** since the query started. The two close cases distinguish a query age of 1,000 from 1,001 ms. A published request is no longer subject to this limit.

Run the native and browser probes as follows on a Linux host with the probe dependencies:

```sh
probe=crates/parity-tests/host-probes/x11
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs target/cm-reference/archives "$CHROME" codemirror,@codemirror/theme-one-dark "$probe/browser-a11y.mjs" "$probe/a11y-driver.mjs"
bash "$probe/replay.sh"
```

The final five rows of `browser-a11y.txt` check the same interaction on two hosts:

- Chromium uses the pinned `autocompletion` extension, `startCompletion`, and real debugging-pipe composition and key input. The driver checks `completionStatus`, `currentCompletions`, `selectedCompletion`, `selectedCompletionIndex`, and the `pickedCompletion` annotation against the accessibility tree. The editor controls the list and refers to its selected option as the active descendant.
- On a private X11 display with a US international layout, Ctrl-Space opens the list and Down selects `alpine`. An independent AT-SPI client follows the editor's controller relation and reads the list, option selection, and focus. The editor retains **keyboard** focus. AccessKit reports **accessibility** focus on the active option.
- The XKB dead-acute key starts marked text. The next `e` commits `é` without accepting the option. The following ordinary `e` accepts `alpine`, inserts `e`, removes the popup relation and returns accessibility focus to the editor. Both `e` and `é` are source commit characters. The marked range comes from GPUI platform callbacks, not a simulated key flag. The fixture uses an unfiltered result with a validity callback: the pinned runtime calls it, although the TypeScript documentation advises against that combination.

## Limits

- These tests cover coordinated publication, not equivalence of the UTF-16 constructor that intentionally delivers each deferred reply immediately. Native callers own clocks, provider execution, and delivery. The byte-session polling interface processes multiple due operations in one call; the cases do not establish browser task order for every simultaneous deadline. Native error handling rejects obsolete provider errors; the pinned Promise rejection handler dispatches a close effect even for a stale rejection.
- The host check covers XKB composition through GPUI and Chromium's text-input protocol. It does not exercise an external candidate-window IME, a hardware keyboard, Wayland, mobile, or production editor wiring. The AT-SPI client reads the live relation and focused option; it does not verify speech, announcement order, or custom completion widgets.
- The probe does not add evidence for all exports. Snippet, bracket, list-source, syntax-gating and ranking behavior remain covered by their separate suites. These results are not a claim of full package coverage.
