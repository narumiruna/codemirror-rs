// node crates/parity-tests/tests/fixtures/markdown_catalog_services.mjs <archive-root> > crates/parity-tests/tests/fixtures/markdown_catalog_services.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-catalog-services-')));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {foldable, getIndentation, syntaxTree} = await load('@codemirror/language');
    const bundle = await languages.find(entry => entry.name === 'Markdown').load();
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const source = '# Heading 😀\r\n\r\nparagraph\r\n\r\n> first\r\n> last\r\n\r\n' +
        '<div>\r\n  <section>\r\n    猫\r\n  </section>\r\n</div>\r\n\r\nNext\r\n====\r\n\r\ntail\r\n';
    const lines = [1, 5, 9, 10, 14];
    const {byteAt} = projectedOffsets(source);
    const inspect = state => lines.map(number => {
        const {from, to} = state.doc.line(number);
        const fold = foldable(state, from, to);
        return {line: number, fold: fold ? [byteAt(fold.from), byteAt(fold.to)] : null,
            indent: number === 9 || number === 10 ? getIndentation(state, from) ?? null : undefined,
            html: htmlLanguage.isActiveAt(state, from)};
    });
    const slot = new Compartment();
    const create = extensions => EditorState.create({doc: source, extensions});
    const parser = create([bundle.language, slot.of([])]);
    const combined = parser.update({effects: slot.reconfigure(bundle.support)}).state;
    const removed = combined.update({effects: slot.reconfigure([])}).state;
    assert.equal(syntaxTree(combined), syntaxTree(parser));
    assert.equal(syntaxTree(removed), syntaxTree(parser));
    const parserOnly = inspect(parser);
    const supportOnly = inspect(create(bundle.support));
    const full = inspect(create(bundle.extension));
    assert.deepEqual(inspect(combined), full);
    assert.deepEqual(inspect(removed), parserOnly);
    // The nested HTML element is not at the start of the Markdown HTML block.
    // Its fold and its body's indentation must come from the mounted parser.
    assert.equal(parserOnly[0].fold, null);
    assert.equal(parserOnly[4].fold, null);
    assert.ok(full[0].fold && full[4].fold, JSON.stringify(full));
    assert.deepEqual(parserOnly.slice(1, 4), full.slice(1, 4));
    assert.ok(parserOnly[1].fold && parserOnly[2].html && parserOnly[2].fold);
    assert.ok(parserOnly[3].html && parserOnly[3].indent > 0);
    assert.ok(supportOnly.every(({fold, indent, html}) => fold === null && indent == null && !html));

    const packages = ['@codemirror/language-data', '@codemirror/lang-markdown'].map(packageName => {
        const {name, version, tarball, integrity, commit} = pins.get(packageName);
        return {name, version, tarball, integrity, commit};
    });
    console.log(JSON.stringify({packages, source}));
    for (const [mode, probes] of Object.entries({parserOnly, supportOnly, full})) {
        console.log(JSON.stringify({mode, probes}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
