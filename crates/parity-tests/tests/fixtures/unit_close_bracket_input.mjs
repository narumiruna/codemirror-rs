// node crates/parity-tests/tests/fixtures/unit_close_bracket_input.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {appendFileSync, existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-bracket-input-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
try {
    const {pins, load, install} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    appendFileSync(install('@codemirror/view').url, '\nexport {applyDOMChangeInner};\n');
    const {closeBrackets} = await load('@codemirror/autocomplete');
    const {applyDOMChangeInner, EditorView} = await load('@codemirror/view');
    const {EditorState, EditorSelection: S, Prec, Text, Transaction} = await load('@codemirror/state');
    assert.equal(pins.get('@codemirror/autocomplete').version, '6.20.4');
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    const rows = [
        ['pair then skip', ['\ud800'], [[1, 1]], ['(', ')']],
        ['before ordinary text', ['abc'], [[0, 0]], ['(']],
        ['surround reversed ranges', ['a😀b', '\udc00x'], [[3, 1], [6, 5]], ['[']],
        ['configured supplementary token', ['\udc00'], [[1, 1]], ['😀', '😁'], {brackets: ['😀']}],
        ['configured lone token', ['a'], [[1, 1]], ['\ud800', '\ud801'], {brackets: ['\ud800']}],
        ['external replacement', ['abc'], [[0, 0]], ['('], {from: 1, to: 2}],
        ['multi-character input', ['😀'], [[1, 1]], ['([']],
        ['higher handler consumes', ['😀'], [[1, 1]], ['('], {consume: true}],
        ['disabled', [''], [[0, 0]], ['('], {disabled: true}],
        ['read-only handler declines', ['xx'], [[2, 2]], ['('], {readOnly: true}],
        ['literal LF configured as opener', ['\r'], [[1, 1]], ['\n'], {brackets: ['\n']}],
    ];
    for (const [name, lines, ranges, inserts, options = {}] of rows) {
        let filters = 0, extenders = 0, events = [];
        const view = {
            state: EditorState.create({
                doc: Text.of(lines), selection: S.create(ranges.map(([a, h]) => S.range(a, h))),
                extensions: [EditorState.allowMultipleSelections.of(true), closeBrackets(),
                    Prec.high(EditorView.inputHandler.of(() => !!options.consume)),
                    EditorState.readOnly.of(!!options.readOnly),
                    EditorState.languageData.of(() => options.disabled ? [{closeBrackets: {brackets: []}}] :
                        options.brackets ? [{closeBrackets: {brackets: options.brackets}}] : []),
                    EditorState.transactionFilter.of(tr => { filters++; return tr; }),
                    EditorState.transactionExtender.of(() => { extenders++; return null; }),
                ],
            }), composing: false, compositionStarted: false, inputState: {composing: -1},
            dispatch(tr) { events.push(tr.annotation(Transaction.userEvent)); this.state = tr.state; },
        };
        const steps = [];
        for (const insert of inserts) {
            const {from, to} = view.state.selection.main;
            const a = options.from ?? from, b = options.to ?? to;
            assert(applyDOMChangeInner(view, {from: a, to: b, insert: Text.of([insert])}, null));
            steps.push({lines: view.state.doc.toJSON().map(units),
                ranges: view.state.selection.ranges.map(r => [r.anchor, r.head]),
                event: events.shift() ?? null, filters, extenders});
        }
        console.log(JSON.stringify({name, lines: lines.map(units), ranges, inserts: inserts.map(units),
            options: {...options, brackets: options.brackets?.map(units)}, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
