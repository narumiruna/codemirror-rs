// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// JSONL goes to stdout.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-missing-member.'));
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
        const at = text.indexOf(needle);
        assert(at >= 0 && text.indexOf(needle, at + 1) === -1, needle);
        return at;
    }
    function snapshot(state, source, needles, errorAt) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const nodes = [], errors = [];
        tree.iterate({enter(node) {
            nodes.push([node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) errors.push([node.from, node.to, node.node.parent.name]);
        }});
        assert.deepEqual(errors, errorAt === undefined ? [] : [[errorAt, errorAt, 'MemberExpression']]);
        const folds = [];
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i);
            const fold = foldable(state, from, to);
            if (fold) folds.push([byteAt(from), byteAt(fold.from), byteAt(fold.to)]);
        }
        const text = state.doc.toString();
        const completions = needles.map(needle => {
            const pos = uniqueIndex(text, needle) + needle.length;
            const result = localCompletionSource(new CompletionContext(state, pos, false));
            assert(result, needle);
            return [byteAt(pos), byteAt(result.from), result.options.map(o => [o.label, o.type])];
        });
        return [state, {nodes, folds, completions}];
    }
    function replay(name, source, member, needles) {
        let [state, expected] = snapshot(create(source), source, needles);
        console.log(JSON.stringify({name, source, ...expected}));
        const text = state.doc.toString();
        const from = uniqueIndex(text, `.${member}`) + 1;
        const to = from + member.length;
        const {byteAt} = projectedOffsets(source);
        const deletion = state.update({changes: {from, to}});
        source = projectInput(source, deletion);
        const errorAt = deletion.newDoc.sliceString(from, from + 1) === ';' ? from : deletion.newDoc.lineAt(from).to;
        [state, expected] = snapshot(deletion.state, source, needles, errorAt);
        assert.deepEqual(expected, snapshot(create(source), source, needles, errorAt)[1]);
        console.log(JSON.stringify({name: `${name}: delete member`, change: [byteAt(from), byteAt(to), ''], ...expected}));

        const restoration = state.update({changes: {from, insert: member}});
        source = projectInput(source, restoration);
        [, expected] = snapshot(restoration.state, source, needles);
        assert.deepEqual(expected, snapshot(create(source), source, needles)[1]);
        console.log(JSON.stringify({name: `${name}: restore member`, change: [byteAt(from), byteAt(from), member], ...expected}));
    }

    replay('member at line end in a function',
        'root = 1\ndef run(arg):\n    value = arg.field  \n    items = [\n        value,\n    ]\n    use(items)\ntail = root\n',
        'field', ['use(items', 'tail = root']);
    replay('chained member before a comment and CRLF',
        '# 🐍\r\nroot = 1\ndef café(α):\r\n    valeur = α.node.nom # note\r\n    use(valeur)\nfin = root\r\n',
        'nom', ['valeur = α', 'use(valeur', 'fin = root']);
    replay('member before a semicolon on the first line', 'first = obj.field; later = first\n',
        'field', ['later = first']);
    replay('member at end of input', 'root = 1\ndef run(arg):\n    return arg.field',
        'field', ['return arg']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
