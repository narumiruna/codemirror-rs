// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// For offline replay, use a PATH containing tar and gzip but not curl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-missing-for-colon.'));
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
    function after(text, needle) {
        const start = text.indexOf(needle);
        assert(start >= 0 && text.indexOf(needle, start + 1) < 0, needle);
        return start + needle.length;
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
            if (node.type.isError) {
                errors.push([node.from, node.to, node.node.parent.name, node.node.parent.parent.name]);
            }
        }});
        assert.deepEqual(errors, missingAt == null ? [] : [[missingAt, missingAt, 'Body', 'ForStatement']]);
        const folds = [];
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i);
            const fold = foldable(state, from, to);
            if (fold) folds.push([byteAt(from), byteAt(fold.from), byteAt(fold.to)]);
        }
        const completions = needles.map(needle => {
            const pos = after(state.doc.toString(), needle);
            const result = localCompletionSource(new CompletionContext(state, pos, false));
            assert(result, needle);
            return [byteAt(pos), [byteAt(result.from), result.options.map(o => [o.label, o.type])]];
        });
        return [state, {nodes, folds, completions}];
    }
    function replay(name, source, header, needles) {
        let [state, expected] = snapshot(create(source), source, needles);
        console.log(JSON.stringify({name, source, ...expected}));

        const from = after(state.doc.toString(), header);
        assert.equal(state.doc.sliceString(from, from + 1), ':');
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

    replay('for over destructured values with a following else suite',
        'pairs = [(1, 2)]\nfor key, value in pairs:\n    total = key + value\n    use(total)\nelse:\n    done = pairs\ntail = total\n',
        'for key, value in pairs', ['use(total', 'done = pairs', 'tail = total']);
    replay('nested async for with a header comment and CRLF',
        '# 🐍\r\nasync def café(α):\r\n    async for clé in α: # note\r\n        valeur = clé\r\n        use(valeur)\r\n    return valeur\r\n',
        'async for clé in α', ['valeur = clé', 'use(valeur', 'return valeur']);
    replay('multiline iterable with a commented suite and no final newline',
        'for part in (\n    seed,\n):\n    # suite\n    result = part\n    use(result)',
        'for part in (\n    seed,\n)', ['result = part', 'use(result']);
    replay('for else header before an indented suite',
        'items = []\nfor item in items:\n    use(item)\nelse:\n    fallback = items\n    use(fallback)\ntail = fallback\n',
        'else', ['use(item', 'use(fallback', 'tail = fallback']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
