// Replay YAML comment spans in an ordinary Markdown fence.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'markdown-yaml-lines.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {MarkdownLanguage, markdown} = await load('@codemirror/lang-markdown');
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, LanguageDescription, LanguageSupport} = await load('@codemirror/language');
    for (const [mode, info] of [['stock', 'yaml'], ['configured', 'strict-yaml'], ['fallback', '']]) {
        const content = mode === 'stock' ? yamlLanguage : yamlLanguage.configure({strict: true}, 'strict YAML');
        const child = new LanguageSupport(content);
        const extension = markdown({base: MarkdownLanguage, codeLanguages: [LanguageDescription.of({name: info || 'unused', support: child})],
            defaultCodeLanguage: mode === 'fallback' ? content : undefined});
        const source = '```' + info + '\n# 猫\rhidden: 1\nvisible: 2\n```';
        for (const separator of [null, '\n']) {
            const {units, byteAt} = separator === null ? projectedOffsets(source) : {
                units: source.length, byteAt: at => Buffer.byteLength(source.slice(0, at)),
            };
            const state = EditorState.create({doc: source, extensions: [extension,
                separator === null ? [] : EditorState.lineSeparator.of(separator)]});
            const tree = ensureSyntaxTree(state, units, 10000);
            assert(tree && tree.length === units);
            const token = tree.resolveInner(source.indexOf('#') + 1, 1);
            assert.equal(token.name, 'Comment');
            const comments = [[byteAt(token.from), byteAt(token.to)]];
            const regions = yamlLanguage.findRegions(state).map(({from, to}) => [byteAt(from), byteAt(to)]);
            assert.equal(regions.length, 1);
            console.log(JSON.stringify({mode, separator, source, comments, regions}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
