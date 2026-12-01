// node crates/parity-tests/tests/fixtures/language_data_stream_line_policy.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'catalog-stream-line-policy-'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root; // No download fallback.
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await load('@codemirror/state');
    const {LanguageDescription, syntaxTree} = await load('@codemirror/language');
    const {languages} = await load('@codemirror/language-data');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const support = await LanguageDescription.matchFilename(languages, 'review.diff').load();
    const highlighter = {style: styles => ['inserted', 'deleted'].find(name => styles.includes(tags[name])) ?? null};
    const cases = [null, '\n'].map(separator => {
        let source = '+猫\r-🦀\n+end';
        const initial = source;
        let state = EditorState.create({doc: source, extensions: [support, separator ? EditorState.lineSeparator.of(separator) : []]});
        const observe = (state, source) => {
            const doc = state.doc.toString();
            assert.equal(state.sliceDoc(), separator ? source : source.replaceAll('\r', '\n'));
            const byteAt = units => Buffer.byteLength(source.slice(0, units));
            assert.equal(doc.length, source.length);
            const spans = [];
            highlightTree(syntaxTree(state), highlighter, (from, to, tag) => spans.push([byteAt(from), byteAt(to), tag]));
            return spans;
        };
        const before = observe(state, source);
        const original = state;
        const end = source.indexOf('🦀') + '🦀'.length;
        const edit = [Buffer.byteLength(source.slice(0, end)), '字'];
        state = state.update({changes: {from: end, insert: edit[1]}}).state;
        source = source.slice(0, end) + edit[1] + source.slice(end);
        const after = observe(state, source);
        assert.deepEqual(observe(original, initial), before);
        return {separator, initial, edit, before, after};
    });
    assert.notDeepEqual(cases[0].before, cases[1].before);
    console.log(JSON.stringify(cases));
} finally {
    process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
