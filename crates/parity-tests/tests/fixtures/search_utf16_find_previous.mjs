// node crates/parity-tests/tests/fixtures/search_utf16_find_previous.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_utf16_find_previous.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-find-previous-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {findPrevious, search, SearchQuery, setSearchQuery} = await load('@codemirror/search');
    for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
        assert.equal(pins.get(`@codemirror/${name}`).version, version);
    }

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const range = ({anchor, head, assoc}) => [anchor, head, assoc];
    const scrollEffect = EditorView.scrollIntoView(0).type;
    const high = '\ud835', low = '\udc00', mathA = high + low;

    for (const example of [
        {name: 'overlap before the reversed main selection and after wrap', lines: ['🦀AAAAAA'],
            before: [[0, 1], [8, 7]], main: 1, query: 'aa', ignoreCase: true, steps: 4},
        {name: 'overlap keeps the partial prefix but skips the normalized suffix of a hit',
            lines: ['aﬃf'], query: 'ff', steps: 2},
        {name: 'right clip exposes a high surrogate that would otherwise normalize to A',
            lines: [mathA], before: [[2, 1]], query: high, steps: 2},
        {name: 'reverse wrap exposes a low surrogate that would otherwise normalize to A',
            lines: [mathA], query: low, steps: 2},
        {name: 'an imprecise high-half hit includes the low half', lines: ['😀'], query: '\ud83d'},
        {name: 'wrap uses the original query length rather than the decomposed length',
            lines: ['ffi'], before: [[2, 2]], query: 'ﬃ'},
        {name: 'a literal match crosses a stored LF and keeps content CR',
            lines: ['É\r', 'é'], query: 'é\r\né', ignoreCase: true},
        {name: 'a seam match completes at the end of the third scan window',
            lines: ['ffi'], pad: 20000, query: 'ﬃ'},
        {name: 'the newest window clips a low surrogate and wins over an older full hit',
            lines: [low + 'ffi!' + mathA + 'ffi'], pad: 9998, query: low + 'ﬃ', steps: 2},
    ]) {
        const {name, lines, pad = 0, query, ignoreCase = false, main = 0, steps = 1} = example;
        const contents = lines.slice();
        contents[contents.length - 1] += 'x'.repeat(pad);
        const doc = Text.of(contents);
        const before = example.before ?? [[doc.length, doc.length]];
        const spec = new SearchQuery({search: query, caseSensitive: !ignoreCase, literal: true});
        assert.ok(spec.valid, name);
        let state = EditorState.create({doc, extensions: [search(), EditorState.allowMultipleSelections.of(true)],
            selection: EditorSelection.create(before.map(([anchor, head]) => EditorSelection.range(anchor, head)), main)})
            .update({effects: setSearchQuery.of(spec)}).state;
        const results = [];
        for (let i = 0; i < steps; i++) {
            let tx;
            const handled = findPrevious({state, plugin() { return null; }, dispatch(spec) {
                assert.equal(tx, undefined, name);
                tx = state.update(spec);
            }});
            assert.equal(handled, !!tx, name);
            if (!tx) {
                results.push(null);
                continue;
            }
            assert.ok(tx.changes.empty && tx.newDoc.eq(doc), name);
            const scroll = tx.effects.filter(effect => effect.is(scrollEffect));
            assert.equal(scroll.length, 1, name);
            results.push({selection: tx.newSelection.ranges.map(range), main: tx.newSelection.mainIndex,
                scroll: range(scroll[0].value.range), event: tx.annotation(Transaction.userEvent)});
            state = tx.state;
        }
        console.log(JSON.stringify({name, lines: lines.map(units), pad, before, main, query: units(query),
            ignoreCase, results}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
