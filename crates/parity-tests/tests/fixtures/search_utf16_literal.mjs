// node crates/parity-tests/tests/fixtures/search_utf16_literal.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-literal-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {ChangeSet, EditorState, Text} = await load('@codemirror/state');
    const {SearchCursor, SearchQuery, replaceAll, search, setSearchQuery} = await load('@codemirror/search');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const lines = doc => doc.toJSON().map(units);
    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    const high = '\ud83d', low = '\ude00', pair = high + low;
    const stored = ['A\nB\r', 'C\rD'];

    for (const [name, input, query, from = 0, to] of [
        ['high half in full pair', [pair], high],
        ['low half in full pair', [pair], low],
        ['clipped high half', ['A' + pair + 'B'], high, 1, 2],
        ['clipped low half', ['A' + pair + 'B'], low, 2, 3],
        ['pair does not fit the window', ['A' + pair + 'B'], pair, 1, 2],
        ['imprecise match consumes the rest of the pair', [low + pair + high], low + high],
        ['stored break prevents pairing at the end of a match', ['A' + high, low + pair], high, 1],
        ['stored break matches LF between unpaired halves', [high, low], high + '\n' + low],
        ['same LF unit for content and stored break', stored, '\n'],
        ['CR is separate from stored LF', stored, '\r'],
        ['match a content CR and a stored LF together', stored, 'B\r\nC'],
        ['non-overlapping hits after a partial prefix', ['aababababab'], 'abab'],
    ]) {
        const doc = Text.of(input);
        const end = to ?? doc.length;
        const matches = [...new SearchCursor(doc, query, from, end)]
            .map(hit => [hit.from, hit.to, hit.precise]);
        console.log(JSON.stringify({kind: 'cursor', name, lines: lines(doc), query: units(query),
            range: [from, end], matches}));
    }

    const separator = '::';
    for (const [name, input, query, insert] of [
        ['skip imprecise high half', [pair], high, ['X']],
        ['low-half replacement leaves lone high half', [pair], low, ['X']],
        ['replace only the unpaired high half', [pair + ' ' + high], high, ['X']],
        ['replace multiple low halves in original coordinates', [pair + pair], low, ['XY']],
        ['preserve lone units and stored breaks in replacement', ['A\nB\r', low + 'D'], low, [high + '\n', low]],
    ]) {
        const doc = Text.of(input);
        const initial = EditorState.create({doc, extensions: [search(), EditorState.lineSeparator.of(separator)]});
        const spec = new SearchQuery({search: query, replace: insert.join(separator), caseSensitive: true, literal: true});
        const state = initial.update({effects: setSearchQuery.of(spec)}).state;
        let tx;
        const replaced = replaceAll({state, dispatch(change) { tx = state.update(change); }});
        assert.equal(replaced, !!tx);
        console.log(JSON.stringify({kind: 'replace', name, lines: lines(doc), query: units(query),
            insert: lines(Text.of(insert)), wire: wire(tx?.changes ?? ChangeSet.empty(doc.length)), result: lines(tx?.newDoc ?? doc)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
