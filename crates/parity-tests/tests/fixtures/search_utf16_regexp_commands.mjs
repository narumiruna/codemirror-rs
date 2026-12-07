// node crates/parity-tests/tests/fixtures/search_utf16_regexp_commands.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_utf16_regexp_commands.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-regexp-commands-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {findNext, findPrevious, replaceNext, replaceAll, search, SearchQuery, selectMatches, setSearchQuery} = await load('@codemirror/search');
    for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
        assert.equal(pins.get(`@codemirror/${name}`).version, version);
    }

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    const range = ({anchor, head, assoc}) => [anchor, head, assoc];
    const selection = (sel, repeat) => {
        if (!sel) return null;
        const ranges = sel.ranges.map(range);
        if (repeat) ranges.forEach((r, i) => assert.deepEqual(r, [i, i + 1, -1]));
        return {main: sel.mainIndex, ranges: repeat ? ranges.length : ranges};
    };
    const scrollEffect = EditorView.scrollIntoView(0).type;
    const high = '\ud83d', low = '\ude00', pair = high + low;

    for (const example of [
        {name: 'Select Matches primes Find Previous on the next selection state', action: 'findPrevious',
            input: ['ßssßxxxxxxxxx', 'Ω'], prime: '\\n', pattern: String.raw`(ßs+)\1|(?:\n)(?!)`, ignoreCase: true},
        {name: 'Replace All expands a folded copy after deleting the final pair',
            input: ['ßssßxxxxxxxxx' + pair], cut: [13, 15], pattern: String.raw`(ßs+)\1`, ignoreCase: true, replacement: '<$1>$&'},
        {name: 'Replace All misses an equal independently built compact line',
            input: ['ßssßxxxxxxxxx'], pattern: String.raw`(ßs+)\1`, ignoreCase: true, replacement: '<$1>$&'},
        {name: 'VM Replace Next reuses wide multiline backing for the following window',
            action: 'replaceNext', input: ['Ω#', 'ßssßxxxxxxxxx'], before: [[0, 2]],
            pattern: String.raw`Ω#|(ßs+)\1|(?:\n)(?!)`, ignoreCase: true, replacement: '!'},
        ...[12, 13].flatMap(cut => ['', '|(?:\\n)(?!)'].flatMap(suffix => [
            {name: `VM reverse window width at ${cut} ${suffix}`, action: 'findPrevious',
                input: ['ßssß' + 'x'.repeat(cut - 4) + '#Ω'], before: [[cut, cut]],
                pattern: String.raw`(ßs+)\1|#` + suffix, ignoreCase: true},
            {name: `VM replacement maps a wrapped copy at ${cut} ${suffix}`, action: 'replaceNext',
                input: ['ßssß' + 'x'.repeat(cut - 4) + '#Ω'], before: [[cut, cut + 1]],
                pattern: String.raw`(ßs+)\1|#` + suffix, ignoreCase: true, replacement: '!!'},
        ])),
        {name: 'full and numbered captures keep lone and paired units', input: [high + 'X' + low + pair + high],
            before: [[4, 4], [6, 5]], main: 1, pattern: '(\\p{Surrogate})|(' + pair + ')',
            replacement: '[$&][$1][$2]' + '\ud800'},
        {name: 'longest numeric prefix, leading zeros, unset and empty groups', input: ['abcdefghij'],
            pattern: '(?<first>a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)?()', literal: true,
            replacement: `$$|$$1|$$$1|$01|$0002|$109|$11|$123|$1277|$0|$00|$99|$１|$1${'9'.repeat(25)}|$<first>|$'|$`},
        {name: 'unquote only the template, not text inserted from a capture', input: ['\\n$&'],
            pattern: String.raw`(\\n\$&)`, replacement: String.raw`\n\r\t\\\q\$1|$&`},
        {name: 'literal mode keeps escapes but still expands dollar forms', input: ['\\n$&'],
            pattern: String.raw`(\\n\$&)`, replacement: String.raw`\n\r\t\\\q\$1|$&`, literal: true},
        {name: 'lookaround captures outside the edit range keep exact units', input: [high + 'X' + pair],
            pattern: '(?<=(\\p{Surrogate}))(X)(?=(.))', replacement: '$3$1$2'},
        {name: 'Unicode ignore-case still inserts the original units', input: ['Kſ KS ks'],
            pattern: '(\\w{2})', replacement: '$1', ignoreCase: true, before: [[8, 5]]},
        {name: 'backreference replacements leave a partial-pair miss untouched', input: [high + pair + ' ' + high + high + ' ' + pair + pair],
            pattern: '(\\p{Surrogate}|.)\\1', replacement: '[$1]'},
        {name: 'adjacent deletions map the old selection', input: ['xxyx'], pattern: '(x)|(y)', before: [[4, 3]]},
        {name: 'default separator parses expanded CR and LF together', input: ['A\r', 'B A\r\nB'],
            pattern: '(\\r)(\\n)', replacement: '$1$2', before: [[8, 5]]},
        {name: 'explicit LF keeps captured CR in the line content', input: ['A\r', 'B A\r\nB'],
            pattern: '(\\r)(\\n)', replacement: '$2$1', separator: '\n'},
        {name: 'non-LF separator keeps captured stored break as content LF', input: ['B', 'C'],
            pattern: '(B)(\\n)(C)', replacement: '$&::$3$2$1', separator: '::'},
        {name: 'a separator can span a lone capture and template text', input: ['x' + low + ' X' + low],
            pattern: '(x)(' + low + ')', replacement: '$2::$1\\n$2', separator: low + '::', ignoreCase: true},
        {name: 'zero-width insertions at line edges', input: [pair, ''], pattern: '(^|$)',
            replacement: low + '$1', before: [[2, 2]]},
        {name: 'an empty match with empty replacement still dispatches', input: [''], pattern: '(?:)'},
        {name: 'multiline empty retry at a pair and a stored break', input: [pair, 'a'],
            pattern: '()|(\\n)', replacement: '<$1|$2>'},
        {name: 'no matches for Replace All', input: ['É'], pattern: '(é)', replacement: 'x'},
        {action: 'selectMatches', name: 'search skips initial low but can find a low after a line miss',
            input: [low + pair, 'A', low + 'B' + high], pattern: '(\\p{Surrogate})', before: [[8, 7]], multi: false},
        {action: 'selectMatches', name: 'multiline matches ignore the output separator',
            input: ['A\r', 'B A\r\nB'], pattern: 'a\\r\\nb', separator: '::', ignoreCase: true, before: [[8, 5]]},
        {action: 'selectMatches', name: 'linewise empty hits at pair and stored line edges',
            input: [pair + low, '', 'x'], pattern: '()'},
        {action: 'selectMatches', name: 'an empty hit immediately after a linewise match is suppressed',
            input: ['a', '', 'b'], pattern: '(a)|()'},
        {action: 'selectMatches', name: 'no matches for Select Matches', input: ['x'], pattern: 'y'},
        {action: 'selectMatches', name: 'regex Select Matches accepts 1000 hits', repeat: 1000, pattern: '(x)'},
        {action: 'selectMatches', name: 'regex Select Matches refuses 1001 hits', repeat: 1001, pattern: '(x)'},
        {action: 'findNext', name: 'wrap to the first regex hit before a reversed main range',
            input: ['a' + pair + ' B A'], before: [[0, 1], [7, 6]], main: 1, pattern: 'a', ignoreCase: true},
        {action: 'findNext', name: 'an empty regex hit can select the same caret', input: [pair], pattern: '(?:)'},
        {action: 'findNext', name: 'no match above or below the cursor', input: ['a'], before: [[1, 1]], pattern: 'b'},
        {action: 'findPrevious', name: 'a clipped right end exposes a high surrogate',
            input: [pair], before: [[1, 1]], pattern: '\\p{Surrogate}'},
        {action: 'findPrevious', name: 'reverse wrap skips a trail unit at the suffix edge',
            input: [high + 'A' + pair + high], before: [[0, 0]], pattern: '\\p{Surrogate}'},
        {action: 'findPrevious', name: 'the newest reverse window starts inside a match',
            input: ['Xfoo'], pad: 9998, before: [[10002, 10002]], pattern: 'foo'},
        {action: 'findPrevious', name: 'a match near the window start needs a larger window',
            input: ['foofoo'], pad: 9997, before: [[10003, 10003]], pattern: 'foo'},
        {action: 'replaceNext', name: 'select a match without replacing a different range',
            input: ['a' + pair + ' b'], before: [[1, 2]], pattern: '(.)', replacement: 'x'},
        {action: 'replaceNext', name: 'capture and replace the selected lone surrogate then move to the next hit',
            input: [high + 'X' + high], before: [[1, 0]], pattern: '(\\p{Surrogate})', replacement: '$1::' + low, separator: '::'},
        {action: 'replaceNext', name: 'an empty match can be replaced at the current caret',
            input: [pair, ''], before: [[2, 2]], pattern: '$', replacement: 'q'},
        {action: 'replaceNext', name: 'map a wrapped match through the selected replacement',
            input: ['a b a'], before: [[4, 5]], pattern: '(a)|(b)', replacement: '$&$1$2'},
        {action: 'replaceNext', name: 'a final replaced positive match without a next selection',
            input: ['a' + pair], before: [[1, 3]], pattern: '(' + pair + ')', replacement: '$&'},
        {action: 'replaceNext', name: 'read-only state does not replace a selected regex match',
            input: [pair], before: [[0, 2]], pattern: '(' + pair + ')', replacement: 'x', readOnly: true},
        {action: 'replaceAll', name: 'read-only state does not replace all regex matches',
            input: [pair], pattern: '(' + pair + ')', replacement: 'x', readOnly: true},
        {action: 'findNext', name: 'read-only state still navigates a regex match',
            input: [pair], pattern: '(' + pair + ')', readOnly: true},
    ]) {
        const {action = 'replaceAll', name, input = [''], repeat = 0, pad = 0, before = [[0, 0]], main = 0,
            pattern, replacement = '', literal = false, ignoreCase = false, separator = '', multi = true,
            readOnly = false} = example;
        const extensions = [search(), EditorState.allowMultipleSelections.of(multi)];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        if (readOnly) extensions.push(EditorState.readOnly.of(true));
        const contents = repeat ? ['x'.repeat(repeat)] : input.slice();
        contents[contents.length - 1] += 'x'.repeat(pad);
        let doc = Text.of(contents);
        if (example.cut) doc = doc.replace(...example.cut, Text.empty);
        let state = EditorState.create({doc, extensions,
            selection: EditorSelection.create(before.map(([anchor, head]) => EditorSelection.range(anchor, head)), main)});
        if (example.prime) {
            state = state.update({effects: setSearchQuery.of(new SearchQuery({search: example.prime, regexp: true}))}).state;
            assert.ok(selectMatches({state, dispatch(spec) { state = state.update(spec).state; }}));
            assert.equal(state.doc, doc);
        }
        const query = new SearchQuery({search: pattern, replace: replacement, regexp: true, caseSensitive: !ignoreCase, literal});
        assert.ok(query.valid, name);
        state = state.update({effects: setSearchQuery.of(query)}).state;
        let tx;
        const view = {state, plugin() { return null; }, dispatch(spec) {
            assert.equal(tx, undefined, name);
            tx = state.update(spec);
        }};
        const commands = {findNext, findPrevious, replaceNext, replaceAll, selectMatches};
        assert.equal(commands[action](view), !!tx, name);
        let result = null;
        if (tx) {
            const scroll = tx.effects.filter(effect => effect.is(scrollEffect));
            assert.ok(scroll.length <= 1, name);
            assert.equal(tx.scrollIntoView, false, name);
            if (!action.startsWith('replace')) assert.ok(tx.changes.empty && tx.newDoc.eq(doc), name);
            result = {
                changes: wire(tx.changes), inverse: wire(tx.changes.invert(doc)),
                lines: action.startsWith('replace') ? tx.newDoc.toJSON().map(units) : null,
                selected: selection(tx.selection, repeat), selection: selection(tx.state.selection, repeat),
                scroll: scroll.length ? range(scroll[0].value.range) : null,
                event: tx.annotation(Transaction.userEvent),
            };
        }
        console.log(JSON.stringify({action, name, lines: input.map(units), repeat, pad, before, main, pattern: units(pattern),
            replacement: units(replacement), literal, ignoreCase, separator: units(separator), multi, readOnly, cut: example.cut, prime: example.prime, result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
