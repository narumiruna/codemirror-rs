// node crates/parity-tests/tests/fixtures/html_fold_open_tag.mjs <archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'cm-html-fold.'));
try {
    const {load, installed, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {html} = await load('@codemirror/lang-html');
    const {foldable} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    assert(!existsSync(join(root, 'archives')), 'all archives must be local');
    const create = doc => EditorState.create({doc, extensions: html()});
    function folds(state, source) {
        const {byteAt} = projectedOffsets(source);
        return Array.from({length: state.doc.lines}, (_, index) => {
            const line = state.doc.line(index + 1);
            const fold = foldable(state, line.from, line.to);
            return fold && [byteAt(fold.from), byteAt(fold.to)];
        });
    }

    console.log(JSON.stringify({capture: 'HTML folds where opening tags end on the same line',
        pins: [...installed.keys()].sort().map(name => {
            const {version, integrity} = pins.get(name);
            return [name, version, integrity];
        })}));
    const source = '🦀\r\n<main\r\n  lang="fr"> \r\n<article> <section>\r\né\r\n</section></article>\r\n</main>';
    const initial = create(source);
    const from = initial.doc.line(3).to;
    const to = initial.doc.line(4).from;
    const insert = '';
    const change = initial.update({changes: {from, to, insert}});
    const edited = projectInput(source, change);
    const {byteAt} = projectedOffsets(source);
    const before = folds(initial, source);
    const after = folds(change.state, edited);
    const afterTag = (text, tail) => Buffer.byteLength(text.slice(0, text.indexOf(tail) + tail.length));
    assert.equal(before[2][0], afterTag(source, 'lang="fr">'));
    assert.equal(before[3][0], afterTag(source, '<article>'));
    assert.equal(after[2][0], afterTag(edited, '<article>'));
    assert.deepEqual(after, folds(create(edited), edited));
    console.log(JSON.stringify({source, before, edit: {from: byteAt(from), to: byteAt(to), insert, after}}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
