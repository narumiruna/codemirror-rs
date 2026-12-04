// node crates/parity-tests/tests/fixtures/markdown_catalog_python_data.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-catalog-python-data-')));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const description = languages.find(entry => entry.name === 'Python');
    const slot = new Compartment();
    const md = markdown({codeLanguages: languages, completeHTMLTags: false});
    const source = '# 😀 heading\r\n\r\n> ```PyThOn metadata\r\n' +
        '> def greet():\r\n>     return "猫😀"\r\n> ```\r\n\r\nprose\r\n';
    const create = (raw, extra) => EditorState.create({doc: raw, extensions: [md.extension, extra]});
    const cold = create(source, slot.of([]));
    const original = syntaxTree(cold);
    assert(!description.support);
    const support = await description.load();
    assert.equal(support.language, pythonLanguage);
    assert.equal(syntaxTree(cold), original);
    assert.deepEqual(pythonLanguage.findRegions(cold), []);

    const staged = ensureSyntaxTree(cold, cold.doc.length, 1000);
    assert(staged && staged !== original);
    assert.equal(syntaxTree(cold), original);
    const published = cold.update({}).state;
    assert.equal(syntaxTree(published), staged);
    const marker = pythonLanguage.data.of({fenceProbe: 'python', commentTokens: {line: '# probe'}});
    const configured = published.update({effects: slot.reconfigure(marker)}).state;
    assert.equal(syntaxTree(configured), staged);
    const cleared = configured.update({effects: slot.reconfigure([])}).state;
    assert.equal(syntaxTree(cleared), staged);

    const at = configured.doc.toString().indexOf('heading');
    const edited = configured.update({changes: {from: at, insert: 'π'}}).state;
    const editedSource = source.replace('heading', 'πheading');
    assert.equal(edited.doc.toString(), editedSource.replaceAll('\r\n', '\n'));
    const inspect = (state, raw = source) => {
        const doc = state.doc.toString();
        const {byteAt} = projectedOffsets(raw);
        const positions = [doc.indexOf('metadata'), doc.indexOf('def greet'),
            doc.indexOf('greet'), doc.indexOf('\n>     return'), doc.indexOf('>     return') + 1,
            doc.indexOf('    return'), doc.indexOf('猫😀') + '猫😀'.length,
            doc.lastIndexOf('\n> ```'), doc.indexOf('prose')];
        return positions.map(at => [byteAt(at), ...[-1, 1].map(side => [
            pythonLanguage.isActiveAt(state, at, side),
            state.languageDataAt('fenceProbe', at, side),
            state.languageDataAt('commentTokens', at, side).map(value => value.line ?? null),
            state.languageDataAt('autocomplete', at, side).length,
        ])]);
    };
    const probes = inspect(configured);
    assert.deepEqual(probes, inspect(create(source, marker)));
    assert.deepEqual(inspect(cleared), inspect(published));
    assert.deepEqual(probes[2][2], [true, ['python'], ['# probe', '#'], 0]);
    assert.deepEqual(probes[4][2], [false, [], [null], 0]); // Excluded quote prefix.

    const packages = ['@codemirror/lang-markdown', '@codemirror/language-data', '@codemirror/lang-python']
        .map(packageName => {
            const {name, version, tarball, integrity, commit} = pins.get(packageName);
            return {name, version, tarball, integrity, commit};
        });
    const byte = projectedOffsets(source).byteAt(at);
    console.log(JSON.stringify({packages, source, change: [byte, byte, 'π']}));
    for (const [step, state, raw] of [['pending', cold], ['published', published],
        ['configured', configured], ['edited', edited, editedSource], ['cleared', cleared]]) {
        console.log(JSON.stringify({step, probes: inspect(state, raw)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
