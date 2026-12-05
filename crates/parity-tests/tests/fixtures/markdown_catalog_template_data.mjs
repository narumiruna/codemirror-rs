// node crates/parity-tests/tests/fixtures/markdown_catalog_template_data.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-catalog-template.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {ensureSyntaxTree, LanguageDescription, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Compartment} = await load('@codemirror/state');
    const names = ['Vue', 'Jinja', 'Liquid', 'Angular Template', 'HTML', 'CSS', 'JavaScript'];
    const entries = new Map();
    for (const name of names) entries.set(name, await languages.find(entry => entry.name === name).load());
    const facets = new Map();
    for (const marker of ['Jinja', 'Liquid', 'HTML', 'CSS', 'JavaScript']) {
        facets.set(marker, entries.get(marker).language.data.of({templateFence: marker}));
    }
    const script = '<script>const sample = 1;</script>';
    const style = '<style>a {color: red}</style>';
    for (const [name, lines] of [
        ['vue', ['<div v-if="ok">plain {{name}} text</div>', script, style]],
        ['jinja', ['<div>plain {{name}} text</div>', script, '{# comment #}']],
        ['liquid', ['<div>plain {{name}} text</div>', script, '{% if flag %}yes{% endif %}']],
        ['ng', ['<div>plain {{name}} text</div>', '@if (flag) { <span>yes</span> }']],
    ]) {
        const source = `# 猫😀\r\n\r\n> \`\`\`${name} meta\r\n${lines.map(line => `> ${line}\r\n`).join('')}> \`\`\`\r\n`;
        const slot = new Compartment();
        const initial = EditorState.create({doc: source, extensions: [
            markdown({codeLanguages: info => info === 'ng'
                ? languages.find(entry => entry.name === 'Angular Template')
                : LanguageDescription.matchLanguageName(languages, info, true)}).language,
            entries.get('CSS').support, slot.of([]),
        ]});
        const parsed = ensureSyntaxTree(initial, initial.doc.length, 1000);
        assert.ok(parsed, name);
        const before = initial.update({}).state;
        assert.equal(syntaxTree(before), parsed);
        const state = before.update({effects: slot.reconfigure([...facets.values()])}).state;
        assert.equal(syntaxTree(state), parsed, 'marker configuration replaced syntax');
        const {byteAt} = projectedOffsets(source);
        const doc = state.doc.toString();
        const positions = ['```', '<div', 'plain', '{{name', 'name', 'text', 'sample', 'color', 'comment', 'flag', '> <script>']
            .map(token => doc.indexOf(token)).filter(at => at >= 0).map(at => at + 1);
        const probes = positions.map(at => [byteAt(at), ...[-1, 1].map(side => [
            state.languageDataAt('templateFence', at, side),
            state.languageDataAt('commentTokens', at, side).map(({line, block}) =>
                [line ?? null, block ? [block.open, block.close] : null]),
            state.languageDataAt('closeBrackets', at, side).map(({brackets}) => brackets ?? null),
            state.languageDataAt('autocomplete', at, side).length,
        ])]);
        console.log(JSON.stringify({name, source, probes}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
