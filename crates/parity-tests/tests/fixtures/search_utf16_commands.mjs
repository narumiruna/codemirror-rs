// node crates/parity-tests/tests/fixtures/search_utf16_commands.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_utf16_commands.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-commands-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {findNext, replaceNext, search, SearchQuery, setSearchQuery} = await load('@codemirror/search');
    for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
        assert.equal(pins.get(`@codemirror/${name}`).version, version);
    }

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const lines = doc => doc.toJSON().map(units);
    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    const range = ({anchor, head, assoc}) => [anchor, head, assoc];
    const selection = sel => sel ? {main: sel.mainIndex, ranges: sel.ranges.map(range)} : null;
    const scrollEffect = EditorView.scrollIntoView(0).type;
    const commands = {findNext, replaceNext};
    const high = '\ud83d', low = '\ude00', pair = high + low;

    for (const example of [
        {name: 'find uses the end of the main selection and wraps', input: [pair + 'É e\u0301'],
            before: [[0, 1], [3, 2]], main: 1, query: 'é', ignoreCase: true,
            actions: ['findNext', 'findNext', 'findNext']},
        {name: 'forward wrap clips a pair at the unnormalized query length', input: ['ffi' + pair],
            before: [[2, 2]], query: 'ﬃ' + high, actions: ['findNext', 'findNext']},
        {name: 'wrap does not expand the query length to fit a match', input: ['ffi' + pair],
            before: [[1, 1]], query: 'ﬃ' + high, actions: ['findNext']},
        {name: 'find selects an imprecise normalization hit', input: ['ﬃ f'],
            query: 'f', actions: ['findNext', 'findNext', 'findNext']},
        {name: 'replace advances past one imprecise hit at a time', input: ['ﬃ ﬃ f'],
            query: 'f', insert: 'X', actions: ['replaceNext', 'replaceNext', 'replaceNext']},
        {name: 'a sole imprecise hit dispatches without an edit or scroll', input: ['ﬃ'],
            before: [[1, 0]], query: 'i', insert: 'X', actions: ['replaceNext']},
        {name: 'replace only a low half and map the next match past the inserted lines',
            input: [pair + ' / ' + pair], query: low, insert: '\ud800\nQ\r::\udc00', separator: '::',
            actions: ['replaceNext', 'replaceNext', 'replaceNext']},
        {name: 'delete the only low half and let state map the selection to a caret', input: [pair],
            before: [[2, 1]], query: low, actions: ['replaceNext', 'findNext', 'replaceNext']},
        {name: 'replace wraps to an overlapping match in the old document', input: ['aaa'],
            before: [[3, 1]], query: 'aa', insert: 'b', actions: ['replaceNext', 'findNext']},
        {name: 'same-text replacement still records a change', input: ['e'],
            before: [[0, 1]], query: 'e', insert: 'e', actions: ['replaceNext']},
        {name: 'literal LF matches a stored break after content CR', input: ['A\r', 'B\\n'],
            query: '\r\nB', insert: 'X\r\n' + high, actions: ['findNext', 'replaceNext']},
        {name: 'case-sensitive search rejects a different case', input: ['É'], query: 'é',
            actions: ['findNext', 'replaceNext']},
    ]) {
        const {name, input, query, ignoreCase = false, insert = '', separator = '',
            before = [[0, 0]], main = 0, actions} = example;
        const extensions = [search(), EditorState.allowMultipleSelections.of(true)];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        const doc = Text.of(input);
        let state = EditorState.create({doc, extensions,
            selection: EditorSelection.create(before.map(([anchor, head]) => EditorSelection.range(anchor, head)), main)});
        const searchQuery = new SearchQuery({search: query, replace: insert, caseSensitive: !ignoreCase, literal: true});
        assert.ok(searchQuery.valid, name);
        state = state.update({effects: setSearchQuery.of(searchQuery)}).state;
        const steps = [];
        for (const action of actions) {
            let tx;
            const handled = commands[action]({state, plugin() { return null; }, dispatch(spec) {
                assert.equal(tx, undefined, name);
                tx = state.update(spec);
            }});
            assert.equal(handled, !!tx, name);
            let result = null;
            if (tx) {
                const scroll = tx.effects.filter(effect => effect.is(scrollEffect));
                assert.ok(scroll.length <= 1, name);
                result = {
                    changes: wire(tx.changes), inverse: wire(tx.changes.invert(state.doc)),
                    lines: lines(tx.newDoc), selected: selection(tx.selection), selection: selection(tx.newSelection),
                    scroll: scroll.length ? range(scroll[0].value.range) : null,
                    event: tx.annotation(Transaction.userEvent),
                };
                state = tx.state;
            }
            steps.push({action, result});
        }
        console.log(JSON.stringify({name, lines: lines(doc), before, main, query: units(query),
            ignoreCase, insert: units(insert), separator: units(separator), steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
