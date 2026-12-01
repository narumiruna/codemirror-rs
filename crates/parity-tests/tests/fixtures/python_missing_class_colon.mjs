// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// For offline replay, use a PATH containing tar and gzip but not curl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-missing-class-colon.'));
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
    function snapshot(state, source, needles, missingAt) {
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
        if (missingAt == null) {
            assert.equal(errors.length, 0);
        } else {
            assert.equal(errors.length, 1);
            const [error] = errors;
            assert.equal(error.from, missingAt);
            assert.equal(error.to, missingAt);
            assert.equal(error.parent.name, 'Body');
            assert.equal(error.parent.parent.name, 'ClassDefinition');
        }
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
            return [byteAt(pos), [byteAt(result.from), result.options.map(o => [o.label, o.type])]];
        });
        return [state, {nodes, folds, completions}];
    }
    function replay(name, source, header, needles) {
        let [state, expected] = snapshot(create(source), source, needles);
        console.log(JSON.stringify({name, source, ...expected}));

        const text = state.doc.toString();
        const from = uniqueIndex(text, header) + header.length;
        assert.equal(text[from], ':');
        const {byteAt} = projectedOffsets(source);
        const change = [byteAt(from), byteAt(from + 1), ''];
        const deletion = state.update({changes: {from, to: from + 1}});
        const missingAt = deletion.newDoc.lineAt(from).to;
        source = projectInput(source, deletion);
        [state, expected] = snapshot(deletion.state, source, needles, missingAt);
        assert.deepEqual(expected, snapshot(create(source), source, needles, missingAt)[1]);
        console.log(JSON.stringify({name: `${name}: delete colon`, change, ...expected}));

        const restore = state.update({changes: {from, insert: ':'}});
        source = projectInput(source, restore);
        [, expected] = snapshot(restore.state, source, needles);
        assert.deepEqual(expected, snapshot(create(source), source, needles)[1]);
        console.log(JSON.stringify({name: `${name}: restore colon`, change: [change[0], change[0], ':'], ...expected}));
    }

    replay('multiline bases with a trailing comment and CRLF',
        '# 🐍\r\nseed = 1\r\nclass Café(\r\n    Parent,\r\n):  # note\r\n    field = seed\r\n    other = field\r\ntail = seed\r\n',
        'class Café(\n    Parent,\n)', ['field = seed', 'other = field', 'tail = seed']);
    replay('class inside a function with a later dedented statement',
        'def outer(seed):\n    class Inner(Base):\n        values = [\n            seed,\n        ]\n        other = values\n    result = seed',
        'class Inner(Base)', ['other = values', 'result = seed']);
    replay('class without bases or final newline', 'class Empty:\n    pass', 'class Empty', ['class Empty']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
