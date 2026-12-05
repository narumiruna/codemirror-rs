// node crates/parity-tests/tests/fixtures/markdown_catalog_jsx_data.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-catalog-jsx-data-')));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {javascriptLanguage, jsxLanguage, tsxLanguage} = await load('@codemirror/lang-javascript');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const md = markdown({codeLanguages: languages, completeHTMLTags: false});
    const js = ['//', '/*', '*/'], jsx = [null, '{/*', '*/}'], host = [null, '<!--', '-->'];

    for (const [name, child] of [['JSX', jsxLanguage], ['TSX', tsxLanguage]]) {
        const description = languages.find(entry => entry.name === name);
        const slot = new Compartment();
        const create = (doc, extra) => EditorState.create({doc, extensions: [md.language, extra]});
        const lines = ['```' + name.toLowerCase() + ' meta', 'const a = <div>alpha',
            'omega</div>;', 'const b = 0;', '```'];
        const flat = lines.join('\n') + '\n';
        const cold = create(flat, slot.of([]));
        const original = syntaxTree(cold);
        assert(!description.support);
        const support = await description.load();
        assert.equal(support.language, child);
        assert.equal(child.data, javascriptLanguage.data);
        const marker = support.language.data.of({fenceProbe: name});
        const staged = ensureSyntaxTree(cold, cold.doc.length, 1000);
        assert(staged && staged !== original);
        assert.equal(syntaxTree(cold), original);
        const published = cold.update({}).state;
        const configured = published.update({effects: slot.reconfigure(marker)}).state;
        assert.equal(syntaxTree(configured), staged);

        for (const [mode, source, state] of [
            ['flat', flat, configured],
            ['quoted', lines.map(line => '> ' + line).join('\n') + '\n'],
            ['shifted', ['# 😀 heading', '', ...lines].join('\r\n') + '\r\n'],
            ['utf16', lines.join('\r\n').replace('alpha', 'alpha😀') + '\r\n'],
        ]) {
            const warm = state ?? create(source, marker);
            const doc = warm.doc.toString();
            const {byteAt} = projectedOffsets(source);
            const omega = doc.indexOf('omega');
            const positions = [omega + 1, doc.indexOf('meta') + 1, doc.indexOf('const a'),
                doc.indexOf('alpha') + 1, doc.indexOf('const b')];
            if (mode === 'quoted') positions.push(omega - 2, omega - 1, omega);
            if (mode === 'utf16') positions.push(omega - 1); // Before the CRLF, after 😀.
            const inspect = state => positions.map(at => [byteAt(at), ...[-1, 1].map(side => [
                child.isActiveAt(state, at, side),
                state.languageDataAt('fenceProbe', at, side),
                state.languageDataAt('commentTokens', at, side).map(value => [
                    value.line ?? null, value.block?.open ?? null, value.block?.close ?? null]),
                state.languageDataAt('autocomplete', at, side).length,
            ])]);
            const probes = inspect(warm);
            if (mode !== 'utf16') {
                assert.deepEqual(probes[0][1], [true, [name], [js], 0]);
                assert.deepEqual(probes[0][2], [true, [name], mode === 'flat' ? [jsx, js] : [js], 0]);
            }
            if (mode === 'flat') {
                assert.deepEqual(probes, inspect(create(source, marker)));
                for (const [, before, after] of inspect(cold)) {
                    assert.deepEqual(before, [false, [], [host], 0]);
                    assert.deepEqual(after, before);
                }
            }
            if (mode === 'quoted') {
                // The real query in the gap stays in Markdown. A shifted query in
                // the gap can resolve inside a Script node spanning both segments.
                assert.deepEqual(probes[6][1], [false, [], [host], 0]);
                assert.deepEqual(probes[4][1], [true, [name], [jsx, js], 0]);
            }
            if (mode === 'utf16') assert.deepEqual(probes.at(-1)[1], [true, [name], [js], 0]);
            console.log(JSON.stringify({name, mode, source, probes}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
