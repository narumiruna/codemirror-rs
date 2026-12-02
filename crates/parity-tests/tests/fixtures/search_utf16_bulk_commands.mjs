// node crates/parity-tests/tests/fixtures/search_utf16_bulk_commands.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_utf16_bulk_commands.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-bulk-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {replaceAll, search, SearchQuery, selectMatches, selectSelectionMatches, setSearchQuery} =
        await load('@codemirror/search');
    for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
        assert.equal(pins.get(`@codemirror/${name}`).version, version);
    }

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const lines = doc => doc.toJSON().map(units);
    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    const range = ({anchor, head, assoc}) => [anchor, head, assoc];
    const selection = (sel, repeat) => {
        if (!sel) return null;
        if (repeat) {
            // Check every range, but store only the count for these uniform documents.
            sel.ranges.forEach((r, i) => assert.deepEqual(range(r), [i, i + 1, -1]));
            return {main: sel.mainIndex, consecutive: sel.ranges.length};
        }
        return {main: sel.mainIndex, ranges: sel.ranges.map(range)};
    };
    const scrollEffect = EditorView.scrollIntoView(0).type;
    const commands = {replaceAll, selectMatches, selectSelectionMatches};
    const high = '\ud83d', low = '\ude00', pair = high + low;

    for (const example of [
        {action: 'replaceAll', name: 'normalized imprecise hit skipped and adjacent same-text edits kept',
            input: [pair + 'ﬃfff'], before: [[1, 1], [6, 4]], main: 1, query: 'f', insert: 'f'},
        {action: 'replaceAll', name: 'low halves and lone units match but replacement character does not',
            input: [pair + ' ' + low + '\ufffd ' + pair], before: [[1, 1], [8, 7]], main: 1,
            query: low, insert: '$1\\n\ud800\nX\r::\udc00', separator: '::'},
        {action: 'replaceAll', name: 'a paired high half is imprecise but a lone high unit is precise',
            input: [pair + ' ' + high + ' ' + pair], query: high, insert: low},
        {action: 'replaceAll', name: 'case insensitive normalized matches across stored LF after content CR',
            input: ['É\r', 'B e\u0301\r', 'B'], before: [[6, 6]], query: 'é\r\nb', ignoreCase: true,
            insert: '\udc00\r\nQ\rR\n\ud800'},
        {action: 'replaceAll', name: 'adjacent non-overlapping deletions map the old selection',
            input: ['aaaaa'], before: [[5, 3]], query: 'aa'},
        {action: 'replaceAll', name: 'only imprecise hits means no replacement', input: ['ﬃ'], query: 'i'},
        {action: 'replaceAll', name: 'no case-sensitive hit', input: ['É'], query: 'é', insert: 'x'},
        {action: 'selectMatches', name: 'query selects imprecise hits and makes the first one primary',
            input: [pair + 'ﬃ Ff'], before: [[6, 5]], query: 'f', ignoreCase: true},
        {action: 'selectMatches', name: 'literal low half with multiple selections disabled',
            input: [pair + ' ' + low], query: low, multi: false},
        {action: 'selectMatches', name: 'select matches does not unquote a literal escape',
            input: ['\\n', '\\n'], query: '\\n'},
        {action: 'selectMatches', name: 'select matches with no hit', input: ['x'], query: 'y'},
        {action: 'selectMatches', name: 'query accepts 1000 matches', repeat: 1000, query: 'x'},
        {action: 'selectMatches', name: 'query refuses 1001 matches', repeat: 1001, query: 'x'},
        {action: 'selectSelectionMatches', name: 'copy the exact low unit and keep the later match primary',
            input: [pair + '\ufffd' + pair + ' ' + low], before: [[5, 4]]},
        {action: 'selectSelectionMatches', name: 'selected literal escape is case sensitive',
            input: ['\\n', '\\N \\n'], before: [[8, 6]]},
        {action: 'selectSelectionMatches', name: 'normalize selected text by NFKD and include imprecise hits',
            input: ['ﬃ ffi f'], before: [[7, 6]]},
        {action: 'selectSelectionMatches', name: 'query uses the configured separator and falls back to first match',
            input: ['A::B A', 'B A::B'], before: [[8, 5]], separator: '::'},
        {action: 'selectSelectionMatches', name: 'query with LF matches the original stored break',
            input: ['A\r', 'B A\r', 'B'], before: [[9, 5]]},
        {action: 'selectSelectionMatches', name: 'rendering a stored break can leave no match ranges',
            input: ['a', 'b'], before: [[0, 3]], separator: '::', invalidSelection: true},
        {action: 'selectSelectionMatches', name: 'non-overlapping matches may miss the original start',
            input: ['aaaa'], before: [[3, 1]]},
        {action: 'selectSelectionMatches', name: 'empty selection is not handled', input: ['x']},
        {action: 'selectSelectionMatches', name: 'multiple starting ranges are not handled',
            input: ['xx'], before: [[0, 1], [1, 2]]},
        {action: 'selectSelectionMatches', name: 'selection accepts 1001 matches',
            repeat: 1001, before: [[1001, 1000]]},
        {action: 'selectSelectionMatches', name: 'selection refuses 1002 matches',
            repeat: 1002, before: [[0, 1]]},
    ]) {
        const {action, name, input = [''], repeat = 0, before = [[0, 0]], main = 0, query = '',
            ignoreCase = false, insert = '', separator = '', multi = true, invalidSelection = false} = example;
        const extensions = [search(), EditorState.allowMultipleSelections.of(multi)];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        const doc = Text.of(repeat ? ['x'.repeat(repeat)] : input);
        let state = EditorState.create({doc, extensions,
            selection: EditorSelection.create(before.map(([anchor, head]) => EditorSelection.range(anchor, head)), main)});
        if (action !== 'selectSelectionMatches') {
            const spec = new SearchQuery({search: query, replace: insert, caseSensitive: !ignoreCase, literal: true});
            assert.ok(spec.valid, name);
            state = state.update({effects: setSearchQuery.of(spec)}).state;
        }
        let tx, error = null;
        const view = {state, dispatch(spec) {
            assert.equal(tx, undefined, name);
            tx = spec instanceof Transaction ? spec : state.update(spec);
        }};
        const run = () => commands[action](view);
        if (invalidSelection) {
            assert.throws(run, {name: 'RangeError', message: 'A selection needs at least one range'}, name);
            assert.equal(tx, undefined, name);
            error = 'InvalidSelection';
        } else {
            assert.equal(run(), !!tx, name);
        }
        let result = null;
        if (tx) {
            assert.equal(tx.scrollIntoView, false, name);
            assert.ok(tx.effects.every(effect => !effect.is(scrollEffect)), name);
            if (action !== 'replaceAll') assert.ok(tx.changes.empty && tx.newDoc.eq(doc), name);
            result = {
                changes: wire(tx.changes), inverse: wire(tx.changes.invert(doc)),
                lines: action === 'replaceAll' ? lines(tx.newDoc) : null,
                selected: selection(tx.selection, repeat), selection: selection(tx.state.selection, repeat),
                event: tx.annotation(Transaction.userEvent),
            };
        }
        console.log(JSON.stringify({action, name, lines: input.map(units), repeat, before, main,
            query: units(query), ignoreCase, insert: units(insert), separator: units(separator), multi, error, result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
