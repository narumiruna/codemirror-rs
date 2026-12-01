// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'less-editor-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {less, lessLanguage, lessCompletionSource} = await load('@codemirror/lang-less');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, indentOnInput} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const support = less();
    const create = (source, separator, selection = undefined, extra = []) => EditorState.create({
        doc: separator === null ? source : Text.of(source.split(/\r?\n/)),
        selection,
        extensions: [support, extra, separator === null ? [] : EditorState.lineSeparator.of(separator)],
    });
    function nodes(tree, byteAt) {
        const rows = [];
        let depth = 0;
        tree.iterate({enter(n) { rows.push([n.name, byteAt(n.from), byteAt(n.to), depth++]); },
            leave() { depth--; }});
        return rows;
    }
    function capture(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5_000);
        assert(tree);
        const lines = Array.from({length: state.doc.lines}, (_, idx) => {
            const {from, to} = state.doc.line(idx + 1);
            const fold = foldable(state, from, to);
            return [byteAt(from), byteAt(to), getIndentation(state, from), fold && [byteAt(fold.from), byteAt(fold.to)]];
        });
        const pos = state.doc.toString().indexOf('@ba;') + 3;
        assert(state.languageDataAt('autocomplete', pos).includes(lessCompletionSource));
        const result = lessCompletionSource(new CompletionContext(state, pos, false));
        assert(result);
        return {nodes: nodes(tree, byteAt), lines, completion: [byteAt(pos), byteAt(result.from), result.options.map(o => [o.label, o.type])]};
    }
    const separators = [null, '\n', '\r\n', '||'];
    for (const [name, source, fromWord, insert] of [
        ['comment followed by a declaration', '@base: 1px;\r\n.a {\r\n  // 舟😀\r  @inner: 2px;\r\n  color: @ba;\n}\r\n', 'inner', 'other'],
        ['line break before a declaration continuation', '@base: 1px;\n.a {\r\n    width:\r  @base;\n  color: @ba;\r\n}\n', 'width', 'min-width'],
        ['split a CRLF directly after a line comment', '@base: 1px;\n.a {\r\n  // 舟😀\r\n  @inner: 2px;\n  color: @ba;\r\n}\n', '\r\n  @inner', '\r  @inner'],
    ]) {
        const at = source.indexOf(fromWord), end = at + fromWord.length;
        const edited = source.slice(0, at) + insert + source.slice(end);
        const raw = nodes(lessLanguage.parser.parse(source.replaceAll('\r\n', '\n')), projectedOffsets(source).byteAt);
        const edit = [Buffer.byteLength(source.slice(0, at)), Buffer.byteLength(source.slice(0, end)), insert];
        for (const separator of separators) {
            const before = capture(create(source, separator), source);
            const after = capture(create(edited, separator), edited);
            assert(!before.nodes.some(([kind]) => kind === '⚠'));
            assert(!after.nodes.some(([kind]) => kind === '⚠'));
            console.log(JSON.stringify({name, source, separator, edit, edited, raw, before, after}));
        }
    }
    for (const [name, marked, event] of [
        ['typed after lone CR', '.a {\r\n  // 舟😀\r      ¦\n', 'input.type'],
        ['completed after CRLF', '.a {\n  // 舟😀\r extra\r\n      ¦', 'input.complete'],
        ['pasted after lone CR', '.a {\n  // 舟😀\r      ¦\n', 'input.paste'],
    ]) for (const separator of separators) {
        const source = marked.replace('¦', '');
        const pos = projectedOffsets(marked.slice(0, marked.indexOf('¦'))).units;
        const state = create(source, separator, {anchor: pos}, indentOnInput());
        const tx = state.update({...state.replaceSelection('}'), userEvent: event});
        const {byteAt} = projectedOffsets(source);
        const edits = [];
        tx.changes.iterChanges((from, to, _fromB, _toB, insert) => {
            assert.equal(insert.lines, 1);
            edits.push([byteAt(from), byteAt(to), insert.toString()]);
        });
        let text = Buffer.from(source);
        for (const [from, to, insert] of edits.reverse()) {
            text = Buffer.concat([text.subarray(0, from), Buffer.from(insert), text.subarray(to)]);
        }
        const result = text.toString();
        assert.equal(tx.newDoc.toString(), result.replace(separator === null ? /\r\n?/g : /\r\n/g, '\n'));
        console.log(JSON.stringify({name, source, separator, event, head: byteAt(pos),
            result, caret: projectedOffsets(result).byteAt(tx.newSelection.main.head)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
