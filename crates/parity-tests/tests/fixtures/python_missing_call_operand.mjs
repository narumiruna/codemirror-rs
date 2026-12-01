// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// JSONL goes to stdout. Use a PATH with tar and gzip but no curl for offline replay.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-missing-call-operand.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch);
    const {localCompletionSource, python} = await load('@codemirror/lang-python');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name} ${version}: verified ${integrity}`);
    }

    const create = doc => EditorState.create({doc, extensions: python()});
    function snapshot(state, source, needles) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const nodes = [];
        tree.iterate({enter(node) { nodes.push([node.name, byteAt(node.from), byteAt(node.to)]); }});
        const text = state.doc.toString();
        const completions = needles.map(needle => {
            const from = text.indexOf(needle);
            assert(from >= 0 && text.indexOf(needle, from + 1) === -1, needle);
            const pos = from + needle.length;
            const result = localCompletionSource(new CompletionContext(state, pos, false));
            assert(result, needle);
            return [byteAt(pos), byteAt(result.from), result.options.map(o => [o.label, o.type])];
        });
        return [state, {nodes, completions}];
    }
    function replay(name, source, needles, errorParent = 'BinaryExpression') {
        const operand = ' operand';
        let [state, expected] = snapshot(create(source), source, needles);
        assert(!expected.nodes.some(([type]) => type === '⚠'));
        console.log(JSON.stringify({name, source, ...expected}));

        const from = state.doc.toString().indexOf(operand);
        assert(from >= 0 && state.doc.toString().indexOf(operand, from + 1) < 0);
        const to = from + operand.length;
        const {byteAt} = projectedOffsets(source);
        const change = [byteAt(from), byteAt(to), ''];
        const deletion = state.update({changes: {from, to}});
        source = projectInput(source, deletion);
        [state, expected] = snapshot(deletion.state, source, needles);
        const errors = [];
        syntaxTree(state).iterate({enter(node) {
            if (node.type.isError) errors.push([node.from, node.to, node.node.parent.name]);
        }});
        assert.equal(errors.length, 1);
        assert.equal(errors[0][0], errors[0][1]);
        assert.equal(errors[0][2], errorParent);
        assert.deepEqual(expected, snapshot(create(source), source, needles)[1]);
        console.log(JSON.stringify({name: `${name}: delete operand`, change, ...expected}));

        const restore = state.update({changes: {from, insert: operand}});
        source = projectInput(source, restore);
        [, expected] = snapshot(restore.state, source, needles);
        assert(!expected.nodes.some(([type]) => type === '⚠'));
        assert.deepEqual(expected, snapshot(create(source), source, needles)[1]);
        console.log(JSON.stringify({name: `${name}: restore operand`, change: [change[0], change[0], operand], ...expected}));
    }

    replay('operand before comma',
        'root = 1\ndef run(arg):\n    result = call(1 + operand, arg)\n    use(result)\ntail = root\n',
        [', arg', 'use(result', 'tail = root']);
    replay('power operand before call close', 'result = call(2 ** operand)\nuse(result)\n', ['use(result']);
    replay('comment and CRLF before comma',
        '# 🐍\r\nracine = 1\r\ndef café(α):\r\n    valeur = call(α / operand # note\r\n        , α)\r\n    use(valeur)\r\nfin = racine\r\n',
        [', α', 'use(valeur', 'fin = racine']);
    replay('higher-precedence operand in a keyword argument',
        'def calc(item):\n    prepared = call(key=1 + 2 * operand)\n    return prepared\n',
        ['return prepared']);
    replay('keyword value before comma',
        'root = 1\ndef run(arg):\n    result = call(key= operand, rest=arg)\n    use(result)\ntail = root\n',
        ['rest=arg', 'use(result', 'tail = root'], 'ArgList');
    replay('keyword value before close in nested call',
        'def calc(item):\n    result = outer(inner(key= operand), item)\n    return result\n',
        ['), item', 'return result'], 'ArgList');
    replay('keyword value with CRLF and comment before comma',
        '# 🐍\r\nroot = 1\r\ndef café(α):\r\n    valeur = call(clé= operand # note\r\n        , rest=α)\r\n    use(valeur)\r\nfin = root\r\n',
        ['rest=α', 'use(valeur', 'fin = root'], 'ArgList');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
