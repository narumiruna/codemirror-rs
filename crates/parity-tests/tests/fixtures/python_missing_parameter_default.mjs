// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// JSONL goes to stdout. Use a PATH with tar and gzip but no curl for offline replay.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-parameter-default.'));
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
    function snapshot(state, source, needles, delimiter) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        const text = state.doc.toString();
        const nodes = [], errors = [];
        assert.equal(tree.length, units);
        tree.iterate({enter(node) {
            nodes.push([node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) {
                errors.push([node.from === node.to, node.node.parent.name, node.node.nextSibling?.name,
                    text[node.from]]);
            }
        }});
        assert.deepEqual(errors, delimiter ? [[true, 'ParamList', delimiter, delimiter]] : []);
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

    function replay(name, source, needles, delimiter) {
        const value = ' root + 1';
        let [state, expected] = snapshot(create(source), source, needles);
        console.log(JSON.stringify({name, source, ...expected}));

        const text = state.doc.toString();
        const from = text.indexOf(value);
        assert(from >= 0 && text.indexOf(value, from + 1) < 0);
        const to = from + value.length;
        const {byteAt} = projectedOffsets(source);
        const at = byteAt(from);
        const deletion = state.update({changes: {from, to}});
        source = projectInput(source, deletion);
        [state, expected] = snapshot(deletion.state, source, needles, delimiter);
        assert.deepEqual(expected, snapshot(create(source), source, needles, delimiter)[1]);
        console.log(JSON.stringify({name: `${name}: delete default`, change: [at, byteAt(to), ''], ...expected}));

        const restore = state.update({changes: {from, insert: value}});
        source = projectInput(source, restore);
        [, expected] = snapshot(restore.state, source, needles);
        assert.deepEqual(expected, snapshot(create(source), source, needles)[1]);
        console.log(JSON.stringify({name: `${name}: restore default`, change: [at, at, value], ...expected}));
    }

    replay('default before comma',
        'root = 1\ndef run(arg= root + 1, tail=root):\n    result = use(arg, tail)\n    return result\nlast = root\n',
        ['use(arg', 'return result', 'last = root'], ',');
    replay('default before closing parenthesis',
        'root = 1\ndef run(arg= root + 1):\n    return arg\nlast = root\n',
        ['return arg', 'last = root'], ')');
    replay('annotated keyword-only default with comment and CRLF',
        '# 🐍\r\nroot = 1\r\nasync def café(*, α: int = root + 1 # note\r\n              , β=root):\r\n    résultat = use(α, β)\r\n    return résultat\r\nfin = root\r\n',
        ['use(α', 'return résultat', 'fin = root'], ',');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
