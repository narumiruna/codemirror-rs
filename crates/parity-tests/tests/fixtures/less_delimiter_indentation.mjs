// From the repository root, with Node 22.14+ and the local pinned archives:
// node crates/parity-tests/tests/fixtures/less_delimiter_indentation.mjs <archive-root>
// Compare stdout with less_delimiter_indentation.jsonl.
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(realpathSync(tmpdir()), 'cm-less-delimiter-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {less} = await load('@codemirror/lang-less');
    const {EditorState} = await load('@codemirror/state');
    const {getIndentation, IndentContext, indentUnit} = await load('@codemirror/language');
    const extensions = [less(), indentUnit.of('   '), EditorState.tabSize.of(8)];
    for (const [name, marked] of [
        ['compact empty block', '.a {§}'],
        ['spaces before the closer', '.a {  §}'],
        ['closer after a skipped comment', '.a { /* 🦀 */ §}'],
        ['query before a skipped comment', '.a { §/* 🦀 */ }'],
        ['skipped comment with a later-line closer', '.a { §/* 🦀 */\n}'],
        ['closer on its own line', '  .a {\n  §}'],
        ['non-empty inline block', '.a { x: y; §}'],
        ['unfinished empty block', '.a {§'],
        ['empty keyframe step after a tab and CRLF', '@keyframes a {\r\n\tfrom {§}\r\n}'],
        ['non-empty parenthesized value', '  .a {\n    x: (2\n    §);\n  }'],
    ]) {
        const marker = marked.indexOf('§');
        const source = marked.replace('§', '');
        const pos = projectedOffsets(marked.slice(0, marker)).units;
        const state = EditorState.create({doc: source, extensions});
        const columns = [
            getIndentation(state, pos),
            ...[false, true].map(simulateDoubleBreak =>
                getIndentation(new IndentContext(state, {simulateBreak: pos, simulateDoubleBreak}), pos)),
        ];
        console.log(JSON.stringify({name, source, position: projectedOffsets(source).byteAt(pos), columns}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
