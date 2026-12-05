// node crates/parity-tests/tests/fixtures/utf16_indentation_services.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'normal and biased simulated lines inside a surrogate pair',
        lines: ['\t😀x\r', '  b', '\ud800\n'], tab: 8, indent: '\t\t', br: 2,
        override: [[0, 3], [2, 8], [6, 0]], queries: [[0, 1], [1, 1], [2, -1], [2, 1], [3, -1], [5, 1], [6, -1], [8, 1], [11, 1]]},
    {name: 'a double break at zero affects queries but not simulatedBreak',
        lines: ['  x'], br: 0, double: true, override: [[0, 9]], queries: [[0, -1], [0, 1], [1, 1], [3, -1]]},
    {name: 'a double break at stored line end and clipped text after position',
        lines: ['x\u00a0', 'a'.repeat(99) + '😀' + '\udfff', 'b'], br: 2, double: true,
        queries: [[1, 1], [2, 1], [2, -1], [3, 1], [4, 1], [103, 1], [105, -1]]},
    {name: 'first style wins and services can defer, inherit, or supply a column',
        lines: ['\ufeff z', '\u0085\u3000'], indent: '\u00a0', preferred: '\t', tab: 5,
        rules: [{id: 'low', value: 7, prec: 'low'}, {id: 'default', value: null, at: [2, 3]},
            {id: 'high', value: 4, at: [1, 1], prec: 'high'}],
        queries: [[0, 1], [1, 1], [2, 1], [4, -1], [6, 1]]},
    {name: 'indent range sees planned overrides and includes its final line start',
        lines: ['x😀', '\t x', '\u00a0  ', '\ud800z', 'end'], range: [2, 15], rules: [{id: 'preceding', previous: true}], indent: '\t', tab: 4},
    {name: 'indent range leaves blank lines when no source supplies a column',
        lines: ['  x', '  ', ' \udfff'], range: [0, 9], separator: '::'},
    {name: 'enter splits adjacent brackets and asks for a simulated double break',
        lines: ['  {}', '\ud800'], ranges: [[3, 3]], op: 'enter', rules: [{id: 'double', value: 5, onlyDouble: true}], indent: '\t'},
    {name: 'enter splits a whitespace gap between closedBy JSON nodes',
        lines: ['  { \t }', '\u00a0'], ranges: [[5, 5]], op: 'enter', json: true,
        rules: [{id: 'double', value: 6, onlyDouble: true}], separator: '::'},
    {name: 'a syntax column after deferring services takes precedence over inherited indentation',
        lines: ['  123'], ranges: [[4, 4]], op: 'enter', json: true,
        rules: [{id: 'defer', value: 99, at: [0, 0]}]},
    {name: 'enter uses stock JSON indentation inside a delimiter gap',
        lines: ['  { \t }'], ranges: [[5, 5]], op: 'enter', json: true},
    {name: 'blank line uses the nested JSON reference line',
        lines: ['{', '\t"😀": [', '"\ud800",', '2]', '}'], ranges: [[17, 17]], op: 'blank', json: true},
    {name: 'indent range reads JSON syntax with structured lines',
        lines: ['{', '\t"😀": [', '"\ud800",', '2]', '}'], range: [0, 20], json: true},
    {name: 'indent selection reads the attached JSON syntax',
        lines: ['{', '\t"😀": [', '"\ud800",', '2]', '}'], ranges: [[2, 19]], op: 'selection', json: true},
    {name: 'enter after a range skips whitespace up to an unchanged suffix',
        lines: ['z', '  x😀\u00a0\t\r y', 'q'], ranges: [[6, 8]], op: 'enter', separator: '::', rules: [{id: 'no column', value: null}]},
    {name: 'enter keeps the prefix on a later nonblank line because of the absolute slice',
        lines: ['long preceding line', '    x'], ranges: [[22, 22]], op: 'enter'},
    {name: 'enter clears a whitespace-only prefix and suffix inside the first 99 units',
        lines: ['x', ' \u00a0\ufeff \r', '\udfff'], ranges: [[4, 4]], op: 'enter', separator: '::'},
    {name: 'enter does not clear the prefix at the 100-unit cutoff',
        lines: [' '.repeat(110) + 'x'], ranges: [[100, 100]], op: 'enter', rules: [{id: 'fixed', value: 3}]},
    {name: 'blank line inserts below the last selected line, not inside a pair',
        lines: ['  x', '  []', ' tail', '\ud800'], ranges: [[2, 8]], op: 'blank', rules: [{id: 'line indent', previous: true}]},
    {name: 'blank line clears a short whitespace-only current line',
        lines: ['\t\u00a0', '{}'], ranges: [[1, 1]], op: 'blank', tab: 5, indent: '\t'},
    {name: 'multi-range enter composes edits through surrogate interiors and stored lines',
        lines: ['😀 foo', '() \ud800', '  \udfff'], ranges: [[1, 1], [8, 8], [12, 14]], main: 1,
        op: 'enter', rules: [{id: 'configured', value: 2}], separator: '\r\n'},
    {name: 'normalize selected lines with overrides, excluding final line start',
        lines: ['x😀', '\tx', '\u00a0  ', '\ud800z', 'end'], ranges: [[1, 14]], op: 'selection', rules: [{id: 'preceding', previous: true}]},
    {name: 'indent selection records an identical replacement for a caret inside indent',
        lines: ['  \ud800x', ' y'], ranges: [[1, 1]], op: 'selection', rules: [{id: 'fixed', value: 2}]},
    {name: 'indent selection is handled without dispatch for no edits',
        lines: ['x', ' y'], ranges: [[3, 3]], op: 'selection'},
    {name: 'read-only refuses indent selection without querying services',
        lines: ['y'], ranges: [[1, 1]], op: 'selection', readOnly: true, rules: [{id: 'never', value: 4}]},
    {name: 'read-only refuses indented enter without querying services',
        lines: ['{}'], ranges: [[1, 1]], op: 'enter', readOnly: true, rules: [{id: 'never', value: 4}]},
];

assert.equal(process.argv.length, 3, 'provide pinned archives');
const root = mkdtempSync(join(tmpdir(), 'utf16-indent-services.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/language').version, '6.13.1');
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    const {EditorState, EditorSelection, Text, Transaction, Prec} = await load('@codemirror/state');
    const {IndentContext, getIndentation, indentRange, indentService, indentString, indentUnit} = await load('@codemirror/language');
    const {insertNewlineAndIndent, insertBlankLine, indentSelection} = await load('@codemirror/commands');
    const {json} = await load('@codemirror/lang-json');
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const output = text => text.toJSON().map(units);
    const selectionOf = s => ({main:s.mainIndex, ranges:s.ranges.map(r => [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null])});
    for (const item of cases) {
        const calls = [];
        const extensions = [EditorState.allowMultipleSelections.of(true)];
        if (item.tab) extensions.push(EditorState.tabSize.of(item.tab));
        if (item.indent) extensions.push(indentUnit.of(item.indent));
        if (item.preferred) extensions.push(Prec.high(indentUnit.of(item.preferred)));
        if (item.readOnly) extensions.push(EditorState.readOnly.of(true));
        if (item.separator) extensions.push(EditorState.lineSeparator.of(item.separator));
        if (item.json) extensions.push(json());
        for (const rule of item.rules ?? []) {
            let ext = indentService.of((cx, pos) => {
                calls.push([rule.id, pos, cx.simulatedBreak, cx.options.simulateDoubleBreak ?? false]);
                if (rule.at && (pos < rule.at[0] || pos > rule.at[1]) || rule.onlyDouble && !cx.options.simulateDoubleBreak)
                    return undefined;
                if (rule.previous) return pos === 0 ? 3 : cx.lineIndent(pos - 1, -1) + 2;
                return rule.value;
            });
            if (rule.prec) ext = Prec[rule.prec](ext);
            extensions.push(ext);
        }
        const selection = EditorSelection.create((item.ranges ?? [[0,0]]).map(([a,h]) => EditorSelection.range(a,h,4.5,1,-1)), item.main ?? 0);
        const state = EditorState.create({doc: Text.of(item.lines), selection, extensions});
        let result;
        if (item.queries) {
            const map = new Map(item.override);
            const cx = new IndentContext(state, {simulateBreak: item.br, simulateDoubleBreak: item.double, overrideIndentation: pos => map.get(pos) ?? -1});
            result = {unit: cx.unit, indentString: units(indentString(state, 13)), breakAt: cx.simulatedBreak,
                queries: item.queries.map(([pos,bias]) => {
                    const line = cx.lineAt(pos,bias);
                    return [line.from, units(line.text), units(cx.textAfterPos(pos,bias)), cx.column(pos,bias), cx.lineIndent(pos,bias), getIndentation(cx,pos)];
                })};
        } else if (item.range) {
            const changes = indentRange(state,...item.range);
            result = {changes: JSON.stringify(changes.toJSON()), lines: output(changes.apply(state.doc))};
        } else {
            const command = {enter:insertNewlineAndIndent, blank:insertBlankLine, selection:indentSelection}[item.op];
            let dispatch = null;
            const handled = command({state, dispatch(tr) {
                assert.equal(dispatch,null);
                dispatch = {changes: JSON.stringify(tr.changes.toJSON()), inverse: JSON.stringify(tr.changes.invert(state.doc).toJSON()),
                    lines: output(tr.newDoc), selection: selectionOf(tr.newSelection), scroll: tr.scrollIntoView, event: tr.annotation(Transaction.userEvent)};
            }});
            result = {handled, dispatch};
        }
        console.log(JSON.stringify({...item, lines: item.lines.map(units), before: selectionOf(selection), result, calls}));
    }
} finally {
    rmSync(root, {recursive:true, force:true});
}
