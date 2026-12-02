// node crates/parity-tests/tests/fixtures/json_mounted_bracket_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-mounted-brackets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    const {bracketMatching, forceParsing} = await load('@codemirror/language');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const modes = {
        markdown: markdown({codeLanguages: name => name === 'json' ? jsonLanguage : null}),
        frontmatter: yamlFrontmatter({content: jsonLanguage}),
    };
    const brackets = '\t\r', separator = '||';
    for (const [mode, lines] of [
        ['markdown', ['```json', '[  \t\r', ' ]', '```']],
        ['frontmatter', ['---', 'title: true', '---', '[  \t\r', ' ]']],
    ]) {
        const doc = Text.of(lines), source = doc.toString();
        const byte = pos => Buffer.byteLength(source.slice(0, pos));
        const matching = bracketMatching({brackets});
        const plugin = matching.flat(Infinity).find(part => part instanceof ViewPlugin);
        const state = EditorState.create({doc, extensions: [modes[mode], matching, EditorState.lineSeparator.of(separator)]});
        const view = {state, dispatch(tr) { this.state = this.state.update(tr).state; }};
        assert(forceParsing(view, doc.length, 5000));
        const start = source.lastIndexOf(brackets);
        const checks = [start, start + 1, start + 2].map(pos => {
            const at = view.state.update({selection: {anchor: pos}}).state;
            const marks = [];
            for (const it = plugin.create({state: at}).decorations.iter(); it.value; it.next()) {
                marks.push([byte(it.from), byte(it.to), it.value.spec.class === 'cm-matchingBracket']);
            }
            assert.equal(marks.length, 2);
            return [byte(pos), marks];
        });
        console.log(JSON.stringify({mode, lines, brackets, separator, checks}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
