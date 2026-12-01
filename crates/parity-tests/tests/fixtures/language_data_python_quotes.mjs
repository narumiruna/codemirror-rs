// Run from the repository root: node crates/parity-tests/tests/fixtures/language_data_python_quotes.mjs ARCHIVES
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'catalog-python-quotes.'));
const path = process.env.PATH;
try {
    const bin = join(root, 'bin');
    // The archive loader may use tar and gzip, but it cannot invoke curl.
    mkdirSync(bin);
    for (const tool of ['tar', 'gzip']) symlinkSync(`/usr/bin/${tool}`, join(bin, tool));
    process.env.PATH = bin;
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {EditorState} = await load('@codemirror/state');
    const {forceParsing} = await load('@codemirror/language');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const entry = languages.find(entry => entry.name === 'Python');
    const python = await entry.load();
    for (const [name, marked, keys] of [
        ['triple quote and tracked skip', 'x = |', '""""'],
        ['prefixed triple quote and tracked skip', '# 字😀\r\nx = r|', "''''"],
        ['inside an existing string', 'x = "😀| "', '"'],
        ['before an existing opener', 'x = |"字"', '"'],
        ['before an untracked closer', 'x = "字|"', '"'],
        ['after a completed string', 'x = "字" |;', '"'],
    ]) {
        const [before, after] = marked.split('|');
        const source = before + after;
        const newline = source.includes('\r\n') ? '\r\n' : '\n';
        const view = {
            state: EditorState.create({doc: source, selection: {anchor: before.replaceAll('\r\n', '\n').length},
                extensions: [python.extension, closeBrackets(), EditorState.lineSeparator.of(newline)]}),
            dispatch(transaction) { this.state = this.state.update(transaction).state; },
        };
        const steps = [...keys].map(key => {
            assert(forceParsing(view, view.state.doc.length, 5000));
            const {state} = view;
            const paired = insertBracket(state, key);
            view.state = (paired ?? state.update(state.replaceSelection(key))).state;
            const done = view.state;
            return {key, paired: paired != null, text: done.sliceDoc(),
                head: Buffer.byteLength(done.sliceDoc(0, done.selection.main.head))};
        });
        console.log(JSON.stringify({name, source, head: Buffer.byteLength(before), steps}));
    }
} finally {
    process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
