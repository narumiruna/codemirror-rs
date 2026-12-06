// node crates/languages/tests/fixtures/json_unit_indent_fallback.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-unit-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {IndentContext, forceParsing, getIndentation, indentNodeProp, indentUnit} =
        await load('@codemirror/language');

    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }

    for (const [name, doc, kind] of [
        ['empty inline array after an astral key', '  {"😀": [   ]}', 'Array'],
        ['empty inline object after a tab', '[\t{ \t }]', 'Object'],
        ['inline object with a property', '[\t{ "x": 0 }]', 'Object'],
        ['empty array across lines', '{"a": [\n  ]}', 'Array'],
        ['skipped error before closer', '{"a": [x ]}', 'Array'],
        ['unfinished array with a skipped error', '{"a": [x', 'Array'],
    ]) {
        const slot = new Compartment();
        const configured = jsonLanguage.configure({props: [
            indentNodeProp.add(type => type.name === kind ? null : undefined),
        ]});
        const stock = complete(EditorState.create({doc, extensions: [
            indentUnit.of('  '), EditorState.tabSize.of(4), slot.of(jsonLanguage),
        ]}));
        const fallback = complete(stock.update({effects: slot.reconfigure(configured)}).state);
        const restored = complete(fallback.update({effects: slot.reconfigure(jsonLanguage)}).state);

        const open = doc.indexOf(kind === 'Array' ? '[' : '{');
        const close = doc.indexOf(kind === 'Array' ? ']' : '}', open);
        const end = close < 0 ? doc.length : close;
        const queries = [
            ...[open, open + 1, Math.min(open + 2, end), end, doc.length]
                .map(pos => [pos, null, false, null]),
            [end, null, false, 5],
            [open + 1, open + 1, false, 5],
            [open + 1, open + 1, true, 5],
        ];
        const indent = state => queries.map(([pos, simulateBreak, simulateDoubleBreak, override]) =>
            getIndentation(new IndentContext(state, {simulateBreak, simulateDoubleBreak,
                overrideIndentation: from => from === 0 && override !== null ? override : -1}), pos));
        const stockColumns = indent(stock), fallbackColumns = indent(fallback);
        assert.deepEqual(indent(restored), stockColumns);
        if (name === 'empty inline array after an astral key') {
            assert.deepEqual([open, end, stockColumns[3], fallbackColumns[3]], [9, 13, 2, 8]);
        }
        console.log(JSON.stringify({name, doc, kind, queries, stockColumns, fallbackColumns}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
