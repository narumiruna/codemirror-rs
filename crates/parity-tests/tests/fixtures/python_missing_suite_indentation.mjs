// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// For offline replay, use a PATH containing tar and gzip but not curl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-missing-suite-indentation.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch);
    const {python} = await load('@codemirror/lang-python');
    const {foldable, forceParsing, getIndentation, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name} ${version}: verified ${integrity}`);
    }
    const create = doc => EditorState.create({doc, extensions: [python(), indentUnit.of('    ')]});
    function snapshot(state, source, missingAt) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const nodes = [], errors = [], lines = [];
        tree.iterate({enter(node) {
            const parent = node.node.parent;
            nodes.push([node.name, byteAt(node.from), byteAt(node.to), parent?.name ?? null]);
            if (node.type.isError) errors.push([node.from, node.to, parent?.name, parent?.to]);
        }});
        assert.deepEqual(errors, missingAt == null ? [] : [[missingAt, missingAt, 'Body', missingAt]]);
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return [state, {nodes, lines}];
    }

    function replay(name, source, bodyLine) {
        let [state, expected] = snapshot(create(source), source);
        console.log(JSON.stringify({name, source, ...expected}));
        const doc = state.doc.toString();
        const from = doc.indexOf(bodyLine) + 1;
        assert(from > 0 && doc.indexOf(bodyLine, from) < 0, bodyLine);
        assert.equal(doc.slice(from, from + 4), '    ');
        const {byteAt} = projectedOffsets(source);
        const change = [byteAt(from), byteAt(from + 4), ''];
        const outdent = state.update({changes: {from, to: from + 4}});
        source = projectInput(source, outdent);
        const after = outdent.newDoc.lineAt(from).text;
        const missingAt = from + after.match(/^ */)[0].length;
        [state, expected] = snapshot(outdent.state, source, missingAt);
        assert.deepEqual(expected, snapshot(create(source), source, missingAt)[1]);
        console.log(JSON.stringify({name: `${name}: outdent`, change, ...expected}));

        const restore = state.update({changes: {from, insert: '    '}});
        source = projectInput(source, restore);
        [, expected] = snapshot(restore.state, source);
        assert.deepEqual(expected, snapshot(create(source), source)[1]);
        console.log(JSON.stringify({name: `${name}: restore indentation`, change: [change[0], change[0], '    '], ...expected}));
    }

    replay('function before a top-level sibling',
        'before = 1\ndef café(α):\n    pass\ntail = 2\n', '\n    pass');
    replay('nested function with a suite comment and CRLF',
        '# 🐍\r\nclass Box:\r\n    def café(self):\r\n    # note\r\n        pass\r\n    tail = 2\r\nlast = Box()\r\n', '\n        pass');
    replay('conditional else suite without a final newline',
        'if ready:\n    act()\nelse:\n    pass\ntail = 2', '\n    pass');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
