// node crates/parity-tests/tests/fixtures/python_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'python-stored-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {python} = await load('@codemirror/lang-python');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, indentUnit, matchBrackets} = await load('@codemirror/language');

    function storedByteOffsets(state) {
        const offsets = [0];
        let byte = 0;
        for (const ch of state.doc.toString()) {
            if (ch.length === 2) offsets.push(null);
            offsets.push(byte += Buffer.byteLength(ch));
        }
        return pos => {
            const at = offsets[pos];
            assert(Number.isSafeInteger(at));
            return at;
        };
    }

    function capture(state, byteAt, missingColon = false) {
        const tree = ensureSyntaxTree(state, state.doc.length, 5000);
        assert(tree);
        const nodes = [];
        let depth = 0, errors = 0;
        tree.iterate({
            enter(node) {
                if (node.name === '⚠') {
                    assert.equal(node.from, node.to);
                    assert.equal(node.node.parent.name, 'Body');
                    errors++;
                }
                nodes.push([node.name, byteAt(node.from), byteAt(node.to), depth++]);
            },
            leave() { depth--; },
        });
        assert.equal(errors, Number(missingColon));
        const lines = Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return [byteAt(from), byteAt(to), getIndentation(state, from), fold && [byteAt(fold.from), byteAt(fold.to)]];
        });
        const source = state.doc.toString();
        const pos = source.indexOf('[');
        assert(pos >= 0);
        const hit = matchBrackets(state, pos, 1);
        assert(hit?.matched);
        return {nodes, recovered: errors > 0, lines, bracket: [byteAt(pos), byteAt(hit.end.from), byteAt(hit.end.to)]};
    }

    for (const [name, input, edit, missingColon] of [
        ['CR in a short string inside an array', ['# 🐍', 'def café():', '    return ["left\r)right",', '            item]', 'tail = café()', ''], ['right', '字right']],
        ['CR and LF inside the opening line of a triple-quoted string', ['x = """🧪 alpha\rbeta\\\r\ngamma', 'delta"""', 'next = [1, 2]', '']],
        ['CR before the LF that ends a suite', ['def f():', '    return [1]\r', 'x = 2', '']],
        ['missing colon before content CR and stored LF', ['def f()\r', '    return [1]', 'tail = 2', ''], null, true],
        ['delimited indentation after a content CR', ['arr = [\r    first,', '    second]', '']],
        ['delimited indentation after a content LF', ['arr = [\n    first,', '    second]', '']],
        ['raw CRLF and lone CR control', '# 🐍\rdef café():\r\n    return [\r        item]\r\ntail = café()\r\n'],
    ]) {
        const stored = Array.isArray(input);
        const state = EditorState.create({
            doc: stored ? Text.of(input) : input,
            extensions: [python(), indentUnit.of('    ')],
        });
        if (stored) {
            assert.equal(state.doc.lines, input.length);
            assert.equal(state.doc.toString(), input.join('\n'));
        } else {
            assert.equal(state.doc.toString(), input.replace(/\r\n?/g, '\n'));
        }
        const byteAt = stored ? storedByteOffsets(state) : projectedOffsets(input).byteAt;
        const before = capture(state, byteAt, missingColon);
        let update;
        if (edit) {
            const [word, insert] = edit;
            const from = state.doc.toString().indexOf(word), to = from + word.length;
            assert(from >= 0);
            const next = state.update({changes: {from, to, insert}}).state;
            assert.equal(next.doc.lines, state.doc.lines);
            update = {change: [byteAt(from), byteAt(to), insert], after: capture(next, storedByteOffsets(next))};
        }
        console.log(JSON.stringify({name, input, before, update}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
