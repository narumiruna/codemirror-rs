// node crates/parity-tests/tests/fixtures/lr_data_structured_text.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-stored-lr-data.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {forceParsing} = await load('@codemirror/language');
    const modes = {
        standalone: yamlLanguage,
        markdown: markdown({codeLanguages: name => name === 'yaml' ? yamlLanguage : null}),
        frontmatter: yamlFrontmatter({content: yamlLanguage}),
    };
    for (const [mode, lines, lineIndices] of [
        ['standalone', ['# é🐙\r', 'root: nice'], [1]],
        ['markdown', ['```yaml', '# é🐙\r', 'root: nice', '```'], [2]],
        ['frontmatter', ['---', '# é🐙\r', 'root: nice', '---', '# body\r', 'other: yes'], [2, 5]],
    ]) {
        const doc = Text.of(lines), source = doc.toString(), separator = '||';
        const byteAt = pos => Buffer.byteLength(source.slice(0, pos));
        const state = EditorState.create({doc, extensions: [
            modes[mode], EditorState.lineSeparator.of(separator), yamlLanguage.data.of({wordChars: '@'}),
        ]});
        const view = {state, dispatch(tr) { this.state = this.state.update(tr).state; }};
        assert(forceParsing(view, doc.length, 1000));
        const probes = lineIndices.flatMap(index => {
            const end = doc.line(index).to;
            return [end - 1, end].flatMap(pos => [-1, 1].map(side => [byteAt(pos), side,
                view.state.languageDataAt('wordChars', pos, side), yamlLanguage.isActiveAt(view.state, pos, side)]));
        });
        console.log(JSON.stringify({mode, lines, separator, probes}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
