// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of pinned npm archives');
const root = mkdtempSync(join(tmpdir(), 'cpp-go-explicit-text-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, syntaxTree} = await load('@codemirror/language');
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {goLanguage} = await load('@codemirror/lang-go');

    function capture(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        state = view.state;
        const text = state.doc.toString();
        const byteAt = at => Buffer.byteLength(text.slice(0, at));
        const tree = syntaxTree(state);
        assert.equal(tree.length, text.length);
        let depth = 0;
        const nodes = [];
        tree.iterate({
            enter(node) {
                assert(!node.type.isError);
                nodes.push([depth++, node.type.id, node.name, byteAt(node.from), byteAt(node.to)]);
            },
            leave() { depth--; },
        });
        const lines = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to, text: line} = state.doc.line(number);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), line, getIndentation(state, from) ?? null,
                getIndentation(state, to) ?? null, fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return [state, {text, nodes, lines}];
    }

    for (const [name, language, leading, opener, content, body] of [
        ['cpp', cppLanguage, 'int value = 1;', 'int main() {', '  int value = 2;', '  return 0;'],
        ['go', goLanguage, 'package main||var value = 1', 'func main() {', '  var value = 2', '  return'],
    ]) {
        const source = [leading, opener + '\r', '  // 😀 edge\r', '  // é content\r\n' + content + '\n  // a\rb',
            body, '}', ''].join('||');
        const inserted = '猫';
        const separator = '||';
        let expected;
        for (const strict of [false, true]) {
            const slot = new Compartment();
            const open = doc => EditorState.create({doc, extensions: [
                slot.of(EditorState.lineSeparator.of(separator)), language.configure({strict}),
            ]});
            const [base, before] = capture(open(source));
            assert.equal(before.text, source.replaceAll(separator, '\n'));
            const edge = 'edge\r';
            const at = before.text.indexOf(edge) + edge.length;
            assert.equal(base.doc.lineAt(at).to, at);
            assert.equal(before.text.slice(at - 1, at + 1), '\r\n');
            const [changed, after] = capture(base.update({changes: {from: at, insert: inserted}}).state);
            const sourceAt = source.indexOf(edge) + edge.length;
            assert.deepEqual(after, capture(open(source.slice(0, sourceAt) + inserted + source.slice(sourceAt)))[1]);
            const reconfigured = changed.update({effects: slot.reconfigure([])}).state;
            assert.deepEqual(after, capture(reconfigured)[1]);
            const current = {before, after, edit: [Buffer.byteLength(before.text.slice(0, at)), inserted]};
            if (expected) assert.deepEqual(current, expected);
            expected = current;
        }
        console.log(JSON.stringify({name, source, separator, ...expected}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
