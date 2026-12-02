// Run: node crates/autocomplete/tests/fixtures/close_brackets_utf16.mjs ARCHIVES
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node close_brackets_utf16.mjs ARCHIVES');
const root = mkdtempSync(join(tmpdir(), 'cm-close-units-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Compartment, EditorSelection, EditorState, Prec, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {closeBrackets, closeBracketsKeymap, insertBracket} = await load('@codemirror/autocomplete');
    const {syntaxTree} = await load('@codemirror/language');
    const {python} = await load('@codemirror/lang-python');
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i).toString(16)).join(',');
    const lines = text => text.toJSON().map(units).join('|');
    const fromUnits = encoded => encoded === '' ? '' : String.fromCharCode(...encoded.split(',').map(u => parseInt(u, 16)));
    const fromLines = encoded => Text.of(encoded.split('|').map(fromUnits));
    const selection = (ranges, main) => EditorSelection.create(ranges.map(([anchor, head = anchor]) => EditorSelection.range(anchor, head)), main);
    const decodeSelection = encoded => {
        const [main, ranges] = encoded.split(':');
        return selection(ranges.split(',').map(r => r.split('-').map(Number)), Number(main));
    };
    const encodeSelection = sel => `${sel.mainIndex}:${sel.ranges.map(r => `${r.anchor}-${r.head}`).join(',')}`;
    const insert = text => `insert:${units(text)}`;
    const type = (text, from, to = from, composing = false) => `type:${from}:${to}:${Number(composing)}:${units(text)}`;
    const move = (ranges, main = 0) => `move:${encodeSelection(selection(ranges, main))}`;
    const edit = (from, to, ...insert) => `edit:${from}:${to}:${lines(Text.of(insert))}`;
    const cases = [
        ['split-pair-default-refuses-low-unit', ['\ud83d\ude00'], [[1]], '-', [type('(', 1), 'backspace']],
        ['literal-wrapping-both-directions', ['\udfff\ud83d\ude00!'], [[1, 0], [2, 4]], '-', [insert('['), move([[2], [7]], 1), insert(']')], 1],
        ['adjacent-range-effects', ['ab\udfff!'], [[2, 0], [2, 4]], '-', [insert('['), move([[3], [7]], 1), insert(']')], 1],
        ['lone-close-and-one-unit-mark', [' '], [[0]], 'lone', [type('\ud800', 0), insert('\ud801'), move([[1]]), insert('\ud801'), move([[1]]), 'backspace']],
        ['split-pair-and-backspace', ['\ud83d\ude00'], [[1]], 'before_low', [insert('('), 'backspace']],
        ['supplementary-marker-is-one-unit', ['\udfff'], [[0]], 'astral', [type('🙈', 0), insert('🙉'), move([[2]]), insert('🙉'), 'backspace']],
        ['bmp-closer-crosses-width-boundary', ['\uffff'], [[1]], 'width', [insert('\uffff'), 'backspace']],
        ['last-code-point-wraps-lead-unit', [''], [[0]], 'last', [insert('\u{10ffff}'), 'backspace']],
        ['ecmascript-space-and-config-fallback', ['\ufeff\u0085>'], [[0]], 'empty_before', [insert('('), move([[3]]), insert('('), move([[4]]), insert('(')]],
        ['main-only-tracking-per-asymmetric-skip', [' ', ')'], [[0]], '-', [insert('('), move([[1], [4]]), insert(')'), move([[1], [4]], 1), insert(')')]],
        ['all-or-none-pair-and-delete', [' (x()'], [[0], [2]], '-', [insert('('), move([[2], [4]]), 'backspace']],
        ['delete-multiple-untracked-pairs', ['( )', '[]'], [[1], [5]], '-', [edit(1, 2, ''), move([[1], [4]]), 'backspace']],
        ['token-becomes-a-stored-break', [''], [[0]], 'newline', [insert('\n'), insert('\n'), move([[1]]), insert('\n')]],
        ['skip-reparses-identical-content-lf', [''], [[0]], 'newline', [insert('\n'), edit(1, 2, '\n'), move([[1]]), insert('\n')]],
        ['symmetric-skip-needs-every-mark', [' ', '"'], [[0]], '-', [insert('"'), move([[1], [4]]), insert('"')]],
        ['clear-outside-main-line', [' ', ' '], [[0], [2]], 'separator', [insert('('), move([[1], [5]], 1), insert(')'), move([[1]]), insert(')')]],
        ['content-cr-and-lf-do-not-clear-mark', ['\r\n'], [[0]], 'separator', [insert('('), move([[4]]), move([[1]]), insert(')')]],
        ['edit-maps-mark-and-unselected-line', [' ', ' '], [[0]], '-', [insert('('), edit(0, 0, '', '🙈'), move([[4]]), insert(')')]],
        ['replacement-maps-vs-deletes', [' '], [[0]], '-', [insert('('), edit(1, 2, ')'), move([[1]]), insert(')'), edit(1, 2, ''), edit(1, 1, ')'), move([[1]]), insert(')')]],
        ['read-only-guard-vs-programmatic', ['()'], [[1]], 'readonly', [type('[', 1), 'backspace', insert('[')]],
        ['input-guards-vs-programmatic-token', ['!'], [[1, 0]], 'multi', [type('@@', 0, 1), type('@@@', 0, 1), type('@', 0, 1, true), type('@', 1), insert('@@')]],
        ['positional-data-main-head-first-match', ['\udfff,\ud800,'], [[0], [2]], 'position', [insert('<'), move([[0], [2]], 1), edit(0, 1, ''), edit(1, 2, ''), insert('<'), insert('>')]],
        ['explicit-empty-opening-list', ['()'], [[1]], 'empty_list', [type('(', 1), 'backspace']],
        ['word-rule-at-each-caret', ['😀!\ud800! '], [[0], [4]], 'words', [insert('"'), move([[4]]), insert('"'), move([[2]]), insert('"')]],
        ['supplementary-alphabetic-and-previous-unit', ['𐐀 𐐀'], [[0]], '-', [insert('"'), move([[2]]), insert('"')]],
        ['prefix-with-lossless-unit', ['\ud800r '], [[2]], 'prefix', [insert('"')]],
        ['prefix-reads-configured-separator', ['', 'r '], [[2]], 'prefix_separator', [insert('"')]],
        ['prefix-does-not-count-expanded-separator-as-offsets', ['word', 'r '], [[6]], 'expanded_separator', [insert('"')]],
        ['filter-rejects-changes-before-mark-update', [' )'], [[0]], 'filtered', [insert('('), move([[1]]), insert(')')]],
        ['install-remove-retained-snapshot', [' '], [[0]], 'detached', [type('(', 0), 'install', type('(', 0), 'save', 'remove', type(')', 1), 'install', type(')', 1), 'restore', type(')', 1), 'remove', move([[1]]), 'backspace']],
        ['python-triple-and-skip', ['é = r'], [[5]], 'python', [insert('"'), insert('"'), insert('"'), insert('"'), move([[8]]), insert('"')]],
        ['python-existing-string-node-start', ['"o !k"'], [[0]], 'python', [insert('"'), 'backspace', move([[3]]), insert('"')]],
        ['python-prefixed-string-inside', ['tag = R"x !"'], [[10]], 'python', [insert('"')]],
    ];
    for (const [name, doc, ranges, flag, steps, main = 0] of cases) {
        const compartment = new Compartment();
        const extensions = [compartment.of(flag === 'detached' ? [] : closeBrackets()), EditorState.allowMultipleSelections.of(true)];
        const data = {
            lone: {brackets: ['\ud800']}, before_low: {before: '\ude00'},
            astral: {brackets: ['🙈'], before: '\udfff'}, width: {brackets: ['\uffff']},
            last: {brackets: ['\u{10ffff}']}, empty_before: {before: ''},
            multi: {brackets: ['@', '@@', '@@@']}, empty_list: {brackets: []},
            newline: {brackets: ['\n']}, prefix: {stringPrefixes: ['\ud800r']},
            prefix_separator: {stringPrefixes: ['|r']}, expanded_separator: {stringPrefixes: ['||r']},
        }[flag];
        if (data) extensions.push(EditorState.languageData.of(() => [{closeBrackets: data}]));
        if (flag === 'position') extensions.push(
            EditorState.languageData.of(() => [{closeBrackets: {brackets: []}}]),
            Prec.high(EditorState.languageData.of((_, pos) => pos > 0 ? [{closeBrackets: {brackets: ['<'], before: ','}}] : [])),
        );
        if (flag === 'words') extensions.push(EditorState.languageData.of((_, pos) => pos > 2 ? [{wordChars: '\ud800!'}] : []));
        if (flag === 'readonly') extensions.push(EditorState.readOnly.of(true));
        if (flag === 'separator' || flag === 'expanded_separator') extensions.push(EditorState.lineSeparator.of('||'));
        if (flag === 'prefix_separator') extensions.push(EditorState.lineSeparator.of('|'));
        if (flag === 'filtered') extensions.push(EditorState.changeFilter.of(() => false));
        if (flag === 'python') extensions.push(python());
        const initialDocument = Text.of(doc), initialSelection = selection(ranges, main);
        let state = EditorState.create({doc: initialDocument, selection: initialSelection, extensions}), saved;
        for (const action of steps) {
            const nodes = [];
            if (flag === 'python') {
                let depth = 0;
                syntaxTree(state).iterate({enter(node) { nodes.push(`${depth++}:${node.from}:${node.to}`); }, leave() { depth--; }});
            }
            let tr;
            const [kind, a, b, c, d] = action.split(':');
            if (kind === 'insert') tr = insertBracket(state, fromUnits(a));
            else if (kind === 'type') {
                const handler = state.facet(EditorView.inputHandler)[0];
                const view = {state, compositionStarted: Boolean(Number(c)), composing: Boolean(Number(c)), dispatch(value) { tr = value; }};
                assert.equal(Boolean(handler?.(view, Number(a), Number(b), fromUnits(d))), Boolean(tr));
            } else if (kind === 'backspace') {
                const handled = closeBracketsKeymap[0].run({state, dispatch(value) { tr = value; }});
                assert.equal(handled, Boolean(tr));
            } else if (kind === 'move') tr = state.update({selection: decodeSelection(`${a}:${b}`)});
            else if (kind === 'edit') tr = state.update({changes: {from: Number(a), to: Number(b), insert: fromLines(c)}, filter: false});
            else if (kind === 'install' || kind === 'remove') tr = state.update({effects: compartment.reconfigure(kind === 'install' ? closeBrackets() : [])});
            else if (kind === 'save') saved = state;
            else if (kind === 'restore') state = saved;
            else throw new Error(action);
            let meta = '-';
            if (tr) {
                const changes = [];
                tr.changes.iterChanges((from, to, _fromB, _toB, text) => changes.push(`${from}-${to}=${lines(text)}`), true);
                meta = [tr.annotation(Transaction.userEvent) ?? '', Number(tr.scrollIntoView), tr.effects.length, changes.join(';')].join('/');
                state = tr.state;
            }
            console.log([name, flag, lines(initialDocument), encodeSelection(initialSelection), action, nodes.join(';'), meta,
                lines(state.doc), encodeSelection(state.selection), Number(state.facet(EditorView.inputHandler).length > 0)].join('\t'));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
