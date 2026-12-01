// node crates/parity-tests/tests/fixtures/wast_explicit_text_lines.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-wast-explicit-text.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, getIndentation, syntaxTree} = await load('@codemirror/language');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const snapshot = state => {
        const source = state.doc.toString();
        const byteAt = at => Buffer.byteLength(source.slice(0, at));
        const nodes = [];
        syntaxTree(state).iterate({enter(node) {
            nodes.push([node.name, byteAt(node.from), byteAt(node.to)]);
        }});
        const lines = Array.from({length: state.doc.lines}, (_, i) => {
            const line = state.doc.line(i + 1);
            const fold = foldable(state, line.from, line.to);
            return [line.text, byteAt(line.from), byteAt(line.to), getIndentation(state, line.from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null];
        });
        return {source, nodes, lines};
    };
    for (const [name, separator, lines] of [
        ['content CR before a stored break', '::', ['(module ;; 🦀\r', '  (func (result i32)', '    i32.const 0)', ')']],
        ['embedded CRLF within a stored line', '::', ['(module ;; 🦀\r\n  (func (result i32)', '    i32.const 0)', ')']],
        ['prebuilt lines with default input policy', null, ['(module ;; 🦀\r ignored', '  (func (result i32)', '    i32.const 0)', ')']],
    ]) {
        const source = separator ? lines.join(separator) : null;
        const state = EditorState.create({doc: source ?? Text.of(lines), extensions: [
            wastLanguage, separator ? EditorState.lineSeparator.of(separator) : [],
        ]});
        const before = snapshot(state);
        const offset = before.source.indexOf('const 0') + 'const '.length;
        const start = Buffer.byteLength(before.source.slice(0, offset));
        const insert = '42';
        const edited = state.update({changes: {from: offset, to: offset + 1, insert}}).state;
        console.log(JSON.stringify({name, separator, source, lines, before, edit: [start, start + 1, insert], after: snapshot(edited)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
