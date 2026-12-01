// node search_output_separators.mjs <archive-root> > search_output_separators.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-search-output.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {findNext, getSearchQuery, SearchQuery, search, setSearchQuery} = await load('@codemirror/search');
    const doc = (source, separator) => Text.of(source.split(separator === null ? /\r\n|\r|\n/ : /\r\n|\n/));
    for (const [name, source, separator, literal] of [
        ['default CRLF', '😀 first\r\nnext', null, false],
        ['default lone CR', '😀 first\rnext', null, false],
        ['explicit output preserves a content CR', '😀 first\rnext', '::', true],
        ['custom output', 'first\nnext', '::', false],
        ['literal CRLF output', 'first\nnext', '\r\n', true],
        ['escape only LF in the output', 'a\r\nb', '\r\n', false],
        ['custom expansion does not set the limit', 'a'.repeat(98) + '\r\nb', '::::', true],
        ['cap counts logical units', 'a'.repeat(98) + '\r\nb', null, false],
        ['over cap', 'a'.repeat(99) + '\r\nb', null, false],
        ['cap counts supplementary characters twice', '🚀'.repeat(50) + 'a', null, true],
    ]) {
        const input = doc(source, separator);
        const state = EditorState.create({doc: input, selection: {anchor: 0, head: input.length}, extensions: [
            ...(separator === null ? [] : [EditorState.lineSeparator.of(separator)]), search({literal}),
        ]});
        console.log(JSON.stringify({kind: 'query', name, source, separator, literal, search: getSearchQuery(state).search}));
    }
    for (const [name, source, separator, query] of [
        ['default logical excerpt', 'start\r\né\r\nend', null, 'é\\nend'],
        ['projected excerpt line number', 'before\ré\rnext', null, 'é\\nnext'],
        ['replacement separator in excerpt', 'first\nsecond', '::', 'first\\nsecond'],
        ['excerpt margins before output conversion', `${'prefix word '.repeat(5)}start\nend${' suffix word'.repeat(5)}`, '\r\n', 'start\\nend'],
    ]) {
        const {byteAt} = projectedOffsets(source);
        let state = EditorState.create({doc: doc(source, separator), extensions: [search(), ...(separator === null ? [] : [EditorState.lineSeparator.of(separator)])]});
        state = state.update({effects: setSearchQuery.of(new SearchQuery({search: query, regexp: true}))}).state;
        let tx;
        assert(findNext({state, plugin() { return null; }, dispatch(spec) { tx = state.update(spec); }}));
        const {from, to} = tx.newSelection.main;
        const announcement = tx.effects.find(effect => effect.is(EditorView.announce));
        assert(announcement);
        console.log(JSON.stringify({kind: 'announcement', name, source, separator, query, range: [byteAt(from), byteAt(to)], message: announcement.value}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
