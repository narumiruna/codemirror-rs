// Replay Rust indent-on-input within a contiguous Markdown fence with Node and SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'rust-mounted-indent-input.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {indentOnInput} = await load('@codemirror/language');
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {markdown} = await load('@codemirror/lang-markdown');
    const host = markdown({codeLanguages: info => info === 'rust-conf' ? rustLanguage : null});
    for (const [name, body, insert, event] of [
        ['typed closer after lone CR', 'fn main() {\r\n  // 胡😀\r      |\n}\r\n', '}', 'input.type'],
        ['completed closer after lone CR', 'fn main() {\n  if true {\r\n    // 胡😀\r        |\n  }\r\n}\n', '}', 'input.complete'],
        ['typed closer after CRLF', 'fn main() {\n  // 胡😀\r more\r\n      |', '}', 'input.type'],
        ['pasted closer after LF', 'fn main() {\r\n  // 胡😀\r more\n      |', '}', 'input.paste'],
    ]) for (const separator of [null, '\n', '\r\n', '||']) {
        const marked = '# 編集 😀\r\n\r\n```rust-conf\r\n' + body +
            (body.endsWith('\n') ? '' : '\r\n') + '```\r\n';
        const source = marked.replace('|', '');
        const at = marked.slice(0, marked.indexOf('|')).replace(/\r\n/g, '\n').length;
        const {byteAt} = projectedOffsets(source);
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        const state = EditorState.create({doc, selection: {anchor: at}, extensions: [
            host, indentOnInput(), separator === null ? [] : EditorState.lineSeparator.of(separator),
        ]});
        const transaction = state.update({...state.replaceSelection(insert), userEvent: event});
        const edits = [];
        transaction.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
            assert.equal(inserted.lines, 1);
            edits.push([byteAt(from), byteAt(to), Buffer.from(inserted.toString())]);
        });
        let bytes = Buffer.from(source);
        for (const [from, to, inserted] of edits.reverse()) {
            bytes = Buffer.concat([bytes.subarray(0, from), inserted, bytes.subarray(to)]);
        }
        const result = bytes.toString();
        assert.equal(transaction.newDoc.toString(), result.replace(separator === null ? /\r\n?/g : /\r\n/g, '\n'));
        console.log(JSON.stringify({name, source, separator, head: byteAt(at), insert, event, result,
            caret: projectedOffsets(result).byteAt(transaction.state.selection.main.head)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
