// node crates/parity-tests/tests/fixtures/search_utf16_literal_normalizers.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-literal-normalizers-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6']]) {
        const pin = pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }
    const {SearchCursor, SearchQuery} = await load('@codemirror/search');
    const {EditorState, Text} = await load('@codemirror/state');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const high = '\ud83e', low = '\udd80';
    const transforms = {
        identity: s => s,
        strip: s => s.replaceAll('-', '').replaceAll('\u0301', ''),
        contract: s => s === 'ab' ? 'k' : s === 'ffi' ? 'q' : s,
        expand: s => s.replaceAll('ß', 'ss'),
        append: s => s.replaceAll('ß', 'ßs'),
        surrogate: s => s === '🦀' ? '🦁x' : s === high ? 'H' : s === low ? 'L' : s === '@' ? high : s,
        casing: s => s === '!' ? 'ΟΣ' : s === '?' ? 'Ａ' : s === '@' ? high + 'ΟΣ' : s,
        empty: s => s || 'x',
    };
    const cases = [
        {name: 'NFKD before the callback', text: ['ﬃé ffie é'], query: 'ﬃé', transform: 'strip'},
        {name: 'whole query contracts but adjacent source points do not', text: ['ab k'], query: 'ab', transform: 'contract'},
        {name: 'a source decomposition contracts in one call', text: ['ﬃ q ffi'], query: 'q', transform: 'contract'},
        {name: 'query reorders marks within each span around a lone unit', text: ['a\u0300\u0315' + high + 'b\u0323\u0301'],
            query: 'a\u0315\u0300' + high + 'b\u0301\u0323', transform: 'identity'},
        {name: 'removed points remain in a spanning original range', text: ['a-b ab'], query: 'ab', transform: 'strip'},
        {name: 'accepted imprecise prefix consumes the rest of the expansion', text: ['ßsß'], query: 's', transform: 'expand'},
        {name: 'start after changed prefix is imprecise', text: ['aßb'], query: 'sb', transform: 'expand'},
        {name: 'start after unchanged prefix advances', text: ['aßb'], query: 'sb', transform: 'append'},
        {name: 'appended suffix can match an empty precise range', text: ['ßßs'], query: 's', transform: 'append'},
        {name: 'unchanged high prefix allows a precise low-half start', text: ['🦀'], query: '\udd81x', transform: 'surrogate'},
        {name: 'right clip sends a high unit to the callback', text: ['a🦀'], query: 'H', transform: 'surrogate', range: [1, 2]},
        {name: 'left clip sends a low unit to the callback and the state test', text: ['a🦀'], query: 'L',
            transform: 'surrogate', range: [2, 3], state: true},
        {name: 'empty window calls the normalizer only on the query', text: ['a🦀'], query: 'L', transform: 'surrogate', range: [2, 2]},
        {name: 'callback output can be a lone surrogate', text: [high + '\ufffd@' + low], query: '@', transform: 'surrogate'},
        {name: 'lowercase the callback output with context', text: ['ΟΣ ! ος'], query: '!', transform: 'casing', ignoreCase: true},
        {name: 'lowercase preserves lone output units', text: ['@ ' + high + 'ος ' + high + 'οσ'],
            query: '@', transform: 'casing', ignoreCase: true, state: true},
        {name: 'mapped fullwidth A stays distinct from ASCII a', text: ['Ａ A ?'], query: '?', transform: 'casing', ignoreCase: true},
        {name: 'an originally empty query may map to nonempty', text: ['xx'], query: '', transform: 'empty'},
        {name: 'an empty mapped query still scans but has no candidates', text: ['a-é'], query: '-', transform: 'strip', state: true},
        {name: 'rejection retries a candidate within the same expansion', text: ['ßs'], query: 's', transform: 'expand', state: true, reject: [0]},
        {name: 'rejection keeps a later overlapping start', text: ['aaaa'], query: 'aa', transform: 'identity', state: true, reject: [0]},
        {name: 'state test can reject empty original ranges', text: ['ßsß'], query: 's', transform: 'append', state: true, reject: [0]},
        {name: 'word rule uses original text and runs before the state test', text: ['#é é# é'], query: 'e', transform: 'strip',
            state: true, wholeWord: true, caret: 1, wordChars: '#'},
        {name: 'state test sees original units and logical LF', text: ['a\r', 'ß'], query: 'a\r\nss', transform: 'expand',
            state: true, separator: '::'},
    ];
    for (const row of cases) {
        const {name, text, query, transform, ignoreCase = false, state: stateAware = false, wholeWord = false,
            caret = 0, wordChars = '', separator = '\n', reject = []} = row;
        const doc = Text.of(text);
        const range = row.range ?? [0, doc.length];
        const inputs = [], candidates = [];
        let test;
        if (stateAware) {
            const state = EditorState.create({doc, selection: {anchor: caret}, extensions: [
                EditorState.lineSeparator.of(separator),
                EditorState.languageData.of((_, at) => at === caret ? [{wordChars}] : []),
            ]});
            const spec = new SearchQuery({search: query, literal: true, wholeWord, test(match, original, from, to) {
                assert.equal(original, state);
                const index = candidates.length;
                candidates.push([units(match), from, to, original.selection.main.head]);
                return !reject.includes(index);
            }});
            // The pin does not expose custom normalization on SearchQuery.
            // Reuse the real state-aware predicate on a direct SearchCursor.
            test = spec.getCursor(state, ...range).test;
            assert.equal(typeof test, 'function');
        }
        const cursor = new SearchCursor(doc, query, ...range, input => {
            inputs.push(units(input));
            const mapped = transforms[transform](input);
            return ignoreCase ? mapped.toLowerCase() : mapped;
        }, test);
        const hits = [...cursor].map(({from, to, precise}) => [from, to, precise]);
        console.log(JSON.stringify({name, lines: text.map(units), query: units(query), transform, ignoreCase,
            stateAware, wholeWord, caret, wordChars: units(wordChars), separator: units(separator), reject,
            range, inputs, candidates, hits}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
