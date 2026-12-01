// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// For offline replay, use a PATH containing tar and gzip but not curl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-missing-else-colon.'));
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
            nodes.push([node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) {
                errors.push([node.from, node.to, node.node.parent?.name, node.node.parent?.parent?.name]);
            }
        }});
        assert.deepEqual(errors, missingAt == null ? [] : [[missingAt, missingAt, 'Body', 'IfStatement']]);
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return [state, {nodes, lines}];
    }

    function replay(name, source, header) {
        let [state, expected] = snapshot(create(source), source);
        console.log(JSON.stringify({name, source, ...expected}));

        const doc = state.doc.toString();
        const start = doc.indexOf(header);
        assert(start >= 0 && doc.indexOf(header, start + 1) < 0, header);
        const from = start + header.length;
        assert.equal(state.doc.sliceString(from, from + 1), ':');
        const {byteAt} = projectedOffsets(source);
        const change = [byteAt(from), byteAt(from + 1), ''];
        const deletion = state.update({changes: {from, to: from + 1}});
        const missingAt = deletion.newDoc.lineAt(from).to;
        source = projectInput(source, deletion);
        [state, expected] = snapshot(deletion.state, source, missingAt);
        assert.deepEqual(expected, snapshot(create(source), source, missingAt)[1]);
        console.log(JSON.stringify({name: `${name}: delete colon`, change, ...expected}));

        const restore = state.update({changes: {from, insert: ':'}});
        source = projectInput(source, restore);
        [, expected] = snapshot(restore.state, source);
        assert.deepEqual(expected, snapshot(create(source), source)[1]);
        console.log(JSON.stringify({name: `${name}: restore colon`, change: [change[0], change[0], ':'], ...expected}));
    }

    replay('else after several branches',
        'seed = 2\nif seed > 1:\n    value = seed\n    use(value)\nelif ready:\n    value = 0\nelse:\n    value = 1\n    use(value)\ntail = value\n',
        '\nelse');
    replay('nested else with a header comment and CRLF',
        '# 🐍\r\ndef café(α):\r\n    if α > 0:\r\n        résultat = α\r\n    else: # note\r\n        résultat = -α\r\n        use(résultat)\r\n    return résultat\r\n',
        '\n    else');
    replay('else before a commented suite without a final newline',
        'if enabled:\n    use(primary)\nelse:\n    # fallback\n    result = backup\n    use(result)',
        '\nelse');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
