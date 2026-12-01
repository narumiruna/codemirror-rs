// Replay with Node and the directory of local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'json-fold-query.'));
const path = process.env.PATH;
try {
    for (const tool of ['tar', 'gzip']) symlinkSync(`/usr/bin/${tool}`, join(scratch, tool));
    process.env.PATH = scratch; // No download fallback, even if an archive is absent.
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    Date.now = () => 4_000_000;
    for (const [name, source] of [
        ['nested arrays', '[[\r\n  "😀"\r\n],\r\n  0\r\n]'],
        ['nested arrays after an astral property name', '{"😀":[[\r  42\r\n  ],\r  0\r\n]}'],
        ['unfinished arrays', '[[\r\n  "😀"\r\n'],
        ['empty inner array', '[[],\r\n  0\r\n]'],
    ]) {
        const {byteAt} = projectedOffsets(source);
        const state = EditorState.create({doc: source, extensions: jsonLanguage});
        assert.equal(syntaxTree(state).length, state.doc.length);
        const outer = state.doc.toString().indexOf('[[');
        const end = outer + 2;
        const queries = [
            ['whole first line', 0, state.doc.line(1).to],
            ['exclude outer node start', outer + 1, end],
            ['include outer node start', outer, end],
            ['exclude both node starts', end, end],
            ['end before inner opener', outer + 1, outer + 1],
        ].map(([query, start, end]) => {
            const fold = foldable(state, start, end);
            return [query, [byteAt(start), byteAt(end)], fold ? [byteAt(fold.from), byteAt(fold.to)] : null];
        });
        console.log(JSON.stringify({name, source, queries}));
    }
} finally {
    process.env.PATH = path;
    rmSync(scratch, {recursive: true, force: true});
}
