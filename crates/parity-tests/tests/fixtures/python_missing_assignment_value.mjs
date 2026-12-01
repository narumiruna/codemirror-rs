// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// JSONL goes to stdout.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-missing-value.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch);
    const {localCompletionSource, python} = await load('@codemirror/lang-python');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {foldable, forceParsing, syntaxTree} = await load('@codemirror/language');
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
        const folds = [];
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i);
            const fold = foldable(state, from, to);
            if (fold) folds.push([byteAt(from), byteAt(fold.from), byteAt(fold.to)]);
        }
        const text = state.doc.toString();
        const completions = needles.map(([needle, explicit]) => {
            const from = text.indexOf(needle);
            assert(from >= 0 && text.indexOf(needle, from + 1) === -1, needle);
            const pos = from + needle.length;
            const result = localCompletionSource(new CompletionContext(state, pos, explicit));
            return [byteAt(pos), explicit, result ? [byteAt(result.from), result.options.map(o => [o.label, o.type])] : null];
        });
        return [state, {nodes, folds, completions}];
    }
    function replay(name, source, remove, needles) {
        let [state, expected] = snapshot(create(source), source, needles);
        console.log(JSON.stringify({name, source, ...expected}));
        const at = state.doc.toString().indexOf(remove);
        assert(at >= 0 && state.doc.toString().indexOf(remove, at + 1) === -1, remove);
        const end = at + remove.length;
        const {byteAt} = projectedOffsets(source);
        const change = [byteAt(at), byteAt(end), ''];
        let transaction = state.update({changes: {from: at, to: end}});
        source = projectInput(source, transaction);
        [state, expected] = snapshot(transaction.state, source, needles);
        assert.deepEqual(expected, snapshot(create(source), source, needles)[1]);
        console.log(JSON.stringify({name: `${name}: delete value`, change, ...expected}));

        const restore = [change[0], change[0], remove];
        transaction = state.update({changes: {from: at, insert: remove}});
        source = projectInput(source, transaction);
        [, expected] = snapshot(transaction.state, source, needles);
        assert.deepEqual(expected, snapshot(create(source), source, needles)[1]);
        console.log(JSON.stringify({name: `${name}: restore value`, change: restore, ...expected}));
    }

    replay('value inside a function', '# 🐍\r\nroot = 1\r\ndef run(α):\r\n    café = 42\r\n    use(café)\r\n    return α\r\nend = root\r\n',
        ' 42', [['use(café', false], ['end = root', false], ['run(α):', true]]);
    replay('chained and annotated value before a comment', 'base = 1\ndef run(arg):\n    result: int = cached = 27 # note\n    use(result)\n',
        '27', [['use(result', false], ['# note', true], ['run(arg):', true]]);
    replay('value at end of input', 'base = 1\ndef run(arg):\n    last = 32',
        ' 32', [['last', false], ['last =', true]]);
    replay('value before a semicolon on the first line', 'first = 21; later = first\n',
        '21', [['first =', true], ['later = first', false]]);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
