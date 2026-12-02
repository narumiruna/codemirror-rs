// node crates/parity-tests/tests/fixtures/search_utf16_literal_command_options.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_utf16_literal_command_options.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-literal-command-options-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2] ?? scratch), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {findNext, findPrevious, replaceNext, replaceAll, selectMatches, search, SearchQuery, setSearchQuery} =
        await load('@codemirror/search');
    for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
        assert.equal(pins.get(`@codemirror/${name}`).version, version);
    }

    const commands = {findNext, findPrevious, replaceNext, replaceAll, selectMatches};
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const range = ({anchor, head, assoc}) => [anchor, head, assoc];
    const selection = sel => sel ? {main: sel.mainIndex, ranges: sel.ranges.map(range)} : null;
    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    const scrollEffect = EditorView.scrollIntoView(0).type;

    for (const example of [
        {action: 'findNext', name: 'a rejected match leaves its forward overlap eligible',
            lines: ['banana anana'], query: 'ana', reject: [1]},
        {action: 'findNext', name: 'a clipped wrap end does not create a whole-word boundary',
            lines: ['- catx'], before: [[2, 2]], query: 'cat', wholeWord: true, reject: []},
        {action: 'findNext', name: 'wrapped candidates use casing and word rules at the reversed main head',
            lines: ['a$ A $a a'], before: [[0, 0], [9, 1]], main: 1, query: 'a', ignoreCase: true,
            wholeWord: true, wordAt: 1, extra: '$', reject: [3]},
        {action: 'findNext', name: 'a clipped supplementary character supplies the exact lone candidate unit',
            lines: ['\ud835\udc00'], before: [[1, 1]], query: '\udc00', reject: []},
        {action: 'findPrevious', name: 'use the last accepted overlap even after testing a later rejected one',
            lines: ['banana anana'], before: [[12, 12]], query: 'ana', reject: [1, 9]},
        {action: 'findPrevious', name: 'the reverse wrap window tests word boundaries using the original head',
            lines: ['a$ A $a a'], before: [[2, 1], [9, 9]], query: 'a', ignoreCase: true,
            wholeWord: true, wordAt: 1, extra: '$', reject: [8]},
        {action: 'findPrevious', name: 'a rejected newest window does not hide an older whole-word hit',
            lines: ['ana', 'ana ana'], pad: 10001, before: [[10012, 10012]], query: 'ana',
            wholeWord: true, wordAt: 10012, extra: '$', reject: [10005, 10009]},
        {action: 'replaceNext', name: 'do not replace a rejected selection; select its accepted overlap',
            lines: ['banana anana'], before: [[4, 1]], query: 'ana', replacement: 'Z', reject: [1]},
        {action: 'replaceNext', name: 'only accepted follow-up selection is mapped through a multiline replacement',
            lines: ['É\r', 'b! É\r', 'B! é\r', 'b!'], before: [[4, 0]], query: 'é\r\nB', ignoreCase: true,
            wholeWord: true, wordAt: 0, extra: '$', replacement: '$1\\n\ud800::\udc00\n', separator: '::', reject: [6]},
        {action: 'replaceNext', name: 'an imprecise hit is skipped and the filtered follow-up wraps',
            lines: ['f ﬃ ff'], before: [[2, 2]], query: 'f', replacement: 'Y', reject: [4, 5]},
        {action: 'replaceNext', name: 'an edit dispatches without selection when all following candidates fail',
            lines: ['cat cat'], before: [[3, 0]], query: 'cat', wholeWord: true, replacement: 'X', reject: [4]},
        {action: 'replaceAll', name: 'rejected overlaps do not consume the non-overlapping replacement stream',
            lines: ['banana anana'], before: [[1, 1], [12, 9]], main: 1, query: 'ana',
            replacement: '\ud800::\udc00', separator: '::', reject: [1, 7]},
        {action: 'replaceAll', name: 'whole-word filtering alone honors the main head and edits only precise hits',
            lines: ['㏂ a$ A $a a'], before: [[0, 0], [5, 3]], main: 1, query: 'a', ignoreCase: true,
            wholeWord: true, wordAt: 3, extra: '$', replacement: '\ude00'},
        {action: 'replaceAll', name: 'normalized candidates in one source character are retried after rejection',
            lines: ['ﬃ ﬀ f'], query: 'f', wholeWord: true, replacement: 'X', reject: [0, 4]},
        {action: 'selectMatches', name: 'selection keeps accepted imprecise hits after a rejected precise one',
            lines: ['f ﬃ f'], query: 'f', wholeWord: true, reject: [0]},
        {action: 'selectMatches', name: 'selection counts only accepted overlaps and makes the first one primary',
            lines: ['banana anana'], before: [[12, 9]], query: 'ana', reject: [1, 7]},
        {action: 'selectMatches', name: 'the position of the main head changes which whole-word hits reach the test',
            lines: ['a$ A $a a'], before: [[0, 0], [1, 2]], main: 1, query: 'a', ignoreCase: true,
            wholeWord: true, wordAt: 1, extra: '$', reject: [3]},
        {action: 'selectMatches', name: 'all candidates fail positional validation',
            lines: ['\ud83d\ude00 \ude00'], query: '\ude00', reject: [1, 3]},
        {action: 'replaceNext', name: 'read-only replace next does not evaluate candidate options',
            lines: ['cat cat'], before: [[3, 0]], query: 'cat', wholeWord: true, wordAt: 0, extra: '$',
            replacement: 'X', reject: [], readOnly: true},
        {action: 'replaceAll', name: 'read-only replace all does not evaluate candidate options',
            lines: ['cat cat'], query: 'cat', wholeWord: true, wordAt: 0, extra: '$',
            replacement: 'X', reject: [], readOnly: true},
        {action: 'selectMatches', name: 'read-only state still accepts filtered selections',
            lines: ['cat cat'], query: 'cat', wholeWord: true, reject: [0], readOnly: true},
    ]) {
        const {action, name, lines, pad = 0, before = [[0, 0]], main = 0, query, ignoreCase = false,
            wholeWord = false, wordAt = null, extra = '', reject = null, replacement = '', separator = '',
            readOnly = false} = example;
        const input = lines.slice();
        input[input.length - 1] = ' '.repeat(pad) + input.at(-1);
        const doc = Text.of(input);
        const trace = [];
        const extensions = [search(), EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly)];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        if (wordAt !== null) extensions.push(EditorState.languageData.of((_, at) => {
            trace.push(['word', at]);
            return at === wordAt ? [{wordChars: extra}] : [];
        }));
        const spec = new SearchQuery({search: query, replace: replacement, literal: true,
            caseSensitive: !ignoreCase, wholeWord, test: reject && ((match, original, from, to) => {
                assert.equal(original, state, name);
                trace.push(['test', units(match), from, to, original.selection.main.head]);
                return !reject.includes(from);
            })});
        assert.ok(spec.valid, name);
        const state = EditorState.create({doc, extensions,
            selection: EditorSelection.create(before.map(([a, h]) => EditorSelection.range(a, h)), main)})
            .update({effects: setSearchQuery.of(spec)}).state;
        let tx;
        const handled = commands[action]({state, plugin() { return null; }, dispatch(spec) {
            assert.equal(tx, undefined, name);
            tx = state.update(spec);
        }});
        assert.equal(handled, !!tx, name);
        let result = null;
        if (tx) {
            const scroll = tx.effects.filter(effect => effect.is(scrollEffect));
            assert.ok(scroll.length <= 1 && !tx.scrollIntoView, name);
            if (!action.startsWith('replace')) assert.ok(tx.changes.empty && tx.newDoc.eq(doc), name);
            result = {
                changes: wire(tx.changes), inverse: wire(tx.changes.invert(doc)),
                lines: action.startsWith('replace') ? tx.newDoc.toJSON().map(units) : null,
                selected: selection(tx.selection), selection: selection(tx.newSelection),
                scroll: scroll.length ? range(scroll[0].value.range) : null, event: tx.annotation(Transaction.userEvent),
            };
        }
        console.log(JSON.stringify({action, name, lines: lines.map(units), pad, before, main, query: units(query),
            ignoreCase, wholeWord, wordAt, extra: units(extra), reject, replacement: units(replacement),
            separator: units(separator), readOnly, trace, result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
