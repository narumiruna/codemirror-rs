// Replay Lezer grammar quote input in Markdown fences and YAML body mounts.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lezer-mounted-quotes.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Text} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {forceParsing, LanguageDescription} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {lezer} = await load('@codemirror/lang-lezer');
    const support = lezer();
    const fences = markdown({codeLanguages: [LanguageDescription.of({name: 'Lezer', support})]});
    const wrapper = yamlFrontmatter({content: support});
    const fence = body => '```lezer\r\n' + body + '\r\n```\n';
    const header = '---\r\ntitle: 説明 😀\n---\r\n';
    for (const [mode, name, marked] of [
        ['markdown', 'parsed opener', '# 説明 😀\r\n\r\n' + fence('@top Main { ¦"😀" }')],
        ['markdown', 'inside literal', fence('@top Main { "😀 ¦ " }')],
        ['markdown', 'two mounts', fence('@top Main { ¦"字" }') + '\n' + fence('@top Other { ¦"😀" }')],
        ['markdown', 'after lone CR', fence('@top Main {\r\n  // 😀\r  ¦"x"\r\n  "tail"\n}')],
        ['frontmatter', 'parsed opener', header + '@top Main { ¦"😀" }'],
        ['frontmatter', 'inside literal', header + '@top Main { "😀 ¦ " }'],
        ['frontmatter', 'after lone CR', header + '@top Main {\r\n  // 😀\r  ¦"x"\r\n  "tail"\n}'],
        ['frontmatter', 'header caret', header.replace('説明', '説¦明') + '@top Main { "😀" }'],
    ]) for (const separator of [null, '||']) {
        let source = '';
        const heads = [];
        for (const char of marked) {
            if (char === '¦') heads.push(projectedOffsets(source).units);
            else source += char;
        }
        const input = separator === null ? source : Text.of(source.split(/\r?\n/));
        const view = {state: EditorState.create({doc: input,
            selection: EditorSelection.create(heads.map(at => EditorSelection.cursor(at))),
            extensions: [EditorState.allowMultipleSelections.of(true), closeBrackets(),
                mode === 'markdown' ? fences : wrapper,
                separator === null ? [] : EditorState.lineSeparator.of(separator)],
        }), dispatch(spec) { this.state = this.state.update(spec).state; }};
        const {units, byteAt} = projectedOffsets(source);
        assert(forceParsing(view, units, 5_000));
        const tx = insertBracket(view.state, '"');
        const next = tx ? projectInput(source, tx) : null;
        const afterHeads = tx ? tx.newSelection.ranges.map(r => projectedOffsets(next).byteAt(r.head)) : null;
        console.log(JSON.stringify({mode, name, source, separator, heads: heads.map(byteAt), next, afterHeads}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
