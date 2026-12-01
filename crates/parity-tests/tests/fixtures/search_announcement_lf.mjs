// node crates/parity-tests/tests/fixtures/search_announcement_lf.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-announcement-lf-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {findNext, SearchQuery, search, setSearchQuery} = await load('@codemirror/search');
    const cases = [
        {id: 'content CR at end of matched line', source: '😀 prefix\r\né hit\r\nsuffix'},
        {id: 'content CR within multiline match', source: '🦀é\r\nβ tail', query: String.raw`é\r\nβ`, regexp: true},
        {id: 'content CR within context margin', source: '🦀 hit' + 'x'.repeat(29) + '\r\nnext'},
        {id: 'content CR outside context margin', source: '🦀 hit' + 'x'.repeat(30) + '\r\nnext'},
        {id: 'LF without content CR', source: '🦀 hit\nnext'},
        {id: 'CRLF is a separator when configured', source: '😀 prefix\r\né hit\r\nsuffix', separator: '\r\n'},
        {id: 'default CRLF is a separator', source: '😀 prefix\r\né hit\r\nsuffix', separator: null},
    ];
    for (const {id, source, query = 'hit', regexp = false, separator = '\n'} of cases) {
        const byteAt = separator === '\n' ? pos => {
            const unit = source.charCodeAt(pos);
            assert(!(unit >= 0xdc00 && unit <= 0xdfff), 'expected a UTF-8 boundary');
            return Buffer.byteLength(source.slice(0, pos));
        } : projectedOffsets(source).byteAt;
        let state = EditorState.create({doc: source, extensions: [
            search(), ...(separator === null ? [] : [EditorState.lineSeparator.of(separator)]),
        ]});
        state = state.update({effects: setSearchQuery.of(new SearchQuery({search: query, regexp}))}).state;
        let tx;
        assert(findNext({state, plugin() { return null; }, dispatch(spec) { tx = state.update(spec); }}));
        const {from, to} = tx.newSelection.main;
        const announcement = tx.effects.find(effect => effect.is(EditorView.announce));
        assert(announcement);
        console.log(JSON.stringify({id, source, query, regexp, separator,
            range: [byteAt(from), byteAt(to)], message: announcement.value}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
