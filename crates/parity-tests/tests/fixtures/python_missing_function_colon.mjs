// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// JSONL goes to stdout.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-missing-function-colon.'));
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
    function uniqueIndex(text, needle) {
        const from = text.indexOf(needle);
        assert(from >= 0 && text.indexOf(needle, from + 1) === -1, needle);
        return from;
    }
    function snapshot(state, source, needles, header, missingColon = false) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const nodes = [], errors = [];
        tree.iterate({enter(node) {
            nodes.push([node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) errors.push(node.node);
        }});
        const text = state.doc.toString();
        assert.equal(errors.length, missingColon ? 1 : 0);
        if (missingColon) {
            const [error] = errors;
            const headerLine = state.doc.lineAt(uniqueIndex(text, header) + header.length);
            assert.equal(error.from, headerLine.to);
            assert.equal(error.to, error.from);
            assert.equal(error.parent.name, 'Body');
            assert.equal(error.parent.parent.name, 'FunctionDefinition');
        }
        const folds = [];
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i);
            const fold = foldable(state, from, to);
            if (fold) folds.push([byteAt(from), byteAt(fold.from), byteAt(fold.to)]);
        }
        const completions = needles.map(needle => {
            const pos = uniqueIndex(text, needle) + needle.length;
            const result = localCompletionSource(new CompletionContext(state, pos, false));
            assert(result, needle);
            return [byteAt(pos), byteAt(result.from), result.options.map(o => [o.label, o.type])];
        });
        return [state, {nodes, folds, completions}];
    }
    function replay(name, source, header, needles) {
        let [state, expected] = snapshot(create(source), source, needles, header);
        console.log(JSON.stringify({name, source, ...expected}));

        const text = state.doc.toString();
        const from = uniqueIndex(text, header) + header.length;
        assert.equal(text[from], ':');
        const {byteAt} = projectedOffsets(source);
        const change = [byteAt(from), byteAt(from + 1), ''];
        const deletion = state.update({changes: {from, to: from + 1}});
        source = projectInput(source, deletion);
        [state, expected] = snapshot(deletion.state, source, needles, header, true);
        assert.deepEqual(expected, snapshot(create(source), source, needles, header, true)[1]);
        console.log(JSON.stringify({name: `${name}: delete colon`, change, ...expected}));

        const restore = state.update({changes: {from, insert: ':'}});
        source = projectInput(source, restore);
        [, expected] = snapshot(restore.state, source, needles, header);
        assert.deepEqual(expected, snapshot(create(source), source, needles, header)[1]);
        console.log(JSON.stringify({name: `${name}: restore colon`, change: [change[0], change[0], ':'], ...expected}));
    }

    replay('function with a later statement',
        'root = 1\ndef run(arg):\n    result = call(arg)\n    use(result)\ntail = root\n',
        'def run(arg)', ['call(arg', 'use(result', 'tail = root']);
    replay('async typed header with a trailing comment and CRLF',
        '# 🐍\r\nbase = 1\nasync def café(α) -> int: # note\r\n    valeur = call(α)\r\n    return valeur\nfin = base\r\n',
        'async def café(α) -> int', ['call(α', 'return valeur', 'fin = base']);
    replay('nested multiline header and suite comment',
        'def outer(seed):\n    def inner(\n        part,\n    ):\n        # note\n        items = [\n            part,\n            seed,\n        ]\n        use(items)\n    final = seed\n',
        'def inner(\n        part,\n    )', ['use(items', 'final = seed']);
    replay('first-line function with trailing space and no final newline',
        'def run(arg):  \n    result = call(arg)\n    return result',
        'def run(arg)', ['call(arg', 'return result']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
