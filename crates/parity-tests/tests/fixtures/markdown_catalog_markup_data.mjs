// node crates/parity-tests/tests/fixtures/markdown_catalog_markup_data.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-catalog-markup-data.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const names = ['PHP', 'HTML', 'CSS', 'JavaScript', 'TypeScript', 'SQL', 'PostgreSQL'];
    const supports = [];
    for (const name of names) supports.push(await languages.find(d => d.name === name).load());
    // The native configured Markdown installer supplies the CSS source.
    const extensions = [markdown({codeLanguages: languages}).language, supports[2].support,
        ...supports.map((support, i) => support.language.data.of({fenceProbe: names[i]}))];
    for (const [name, code] of [
        ['php', ['<main>猫 markup</main>', '<?php $value = "😀"; ?>',
            '<script>const sample = 1;</script>', '<style>a {color: red}</style>']],
        ['html', ['<main>猫 markup</main>',
            '<script>const sample = 1;</script>', '<style>a {color: red}</style>']],
        ['js', ['const item = "猫";']],
        ['ts', ['const item: string = "猫";']],
        ['sql', ['SELECT item FROM records;']],
        ['postgresql', ['SELECT item FROM records;']],
        ...['html', 'php'].map(name => [`${name}-jsx`, [
            ...(name === 'php' ? ['<?php $value = "界"; ?>'] : []),
            '<script type="text/jsx">const a = <div>alpha',
            `${'x'.repeat(120)} omega</div>;</script>`,
        ]]),
        ['php-jsx-gap', [
            '<script type="text/jsx">const a = <div>alpha <?php $value = "界"; ?>',
            `${'x'.repeat(170)} omega</div>;</script>`,
        ]],
    ]) {
        const label = name.split('-')[0];
        const source = `# 😀\r\n\r\n> \`\`\`${label}\r\n${code.map(line => `> ${line}\r\n`).join('')}> \`\`\`\r\n`;
        const initial = EditorState.create({doc: source, extensions});
        const parsed = ensureSyntaxTree(initial, initial.doc.length, 1000);
        assert.ok(parsed, name);
        const state = initial.update({}).state;
        assert.equal(syntaxTree(state), parsed);
        const {byteAt} = projectedOffsets(source);
        const doc = state.doc.toString();
        const sites = ['```', 'markup', 'sample', 'color', '> <script>', '$value', 'item', 'alpha', 'omega']
            .map(token => doc.indexOf(token))
            .filter(at => at >= 0)
            .map(at => at + 1);
        const probes = sites.map(at => [byteAt(at), ...[-1, 1].map(side => [
            state.languageDataAt('fenceProbe', at, side),
            state.languageDataAt('commentTokens', at, side).map(({line, block}) =>
                [line ?? null, block ? [block.open, block.close] : null]),
            state.languageDataAt('autocomplete', at, side).length,
        ])]);
        console.log(JSON.stringify({name, source, probes}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
