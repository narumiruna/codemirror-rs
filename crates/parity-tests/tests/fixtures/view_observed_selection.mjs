// Capture with capture_browser_fixture.mjs and @codemirror/view.
import {EditorSelection, EditorState, RangeSet, RangeValue, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const doc = 'a😀bcde\r\nfghij';
const atoms = [[1, 5], [3, 6], [9, 12]];
const cases = [
    {name: 'unknown origin', next: [5, 5]},
    {name: 'keyboard before cutoff', origin: 'keyboard', age: 49, next: [4, 4]},
    {name: 'keyboard at cutoff', origin: 'keyboard', age: 50, next: [4, 4]},
    {name: 'keyboard ignores atoms', origin: 'keyboard', age: 0, atoms, next: [3, 3]},
    {name: 'pointer right on tie across overlapping atoms', origin: 'pointer', age: 0, atoms, next: [3, 3]},
    {name: 'pointer measures distance in UTF-16 units', origin: 'pointer', age: 0, atoms: [[1, 6]], next: [3, 3]},
    {name: 'pointer with no atoms', origin: 'pointer', age: 0, next: [3, 3]},
    {name: 'stale pointer ignores atoms', origin: 'pointer', age: 50, atoms, next: [3, 3]},
    {name: 'pointer expands directed bounds', origin: 'pointer', age: 0, atoms, next: [11, 3]},
    {name: 'pointer lands on old caret after clipping', origin: 'pointer', age: 0, atoms, old: [[6, 6]], next: [3, 3]},
    {name: 'unchanged endpoints', origin: 'keyboard', age: 0, old: [[7, 3]], next: [7, 3]},
    {name: 'same extent with reversed direction', old: [[3, 7]], next: [7, 3]},
    {name: 'unfocused editable', unfocused: true, next: [3, 3]},
    {name: 'unfocused noneditable', unfocused: true, noneditable: true, next: [3, 3]},
    {name: 'read-only still selects', readOnly: true, next: [3, 3]},
    {name: 'ordinary observation replaces multiple ranges', old: [[1, 1], [9, 9]], main: 1, next: [10, 10]},
    {name: 'composition observation retains secondary ranges', composing: true, old: [[1, 1], [9, 9]], main: 1, next: [10, 10]},
    {name: 'keyboard caret at a stored LF after content CR', lines: ['🐙\r', 'tail'], separator: '||', origin: 'keyboard', age: 0, next: [3, 3]},
    {name: 'pointer selection inside a content CRLF', lines: ['a\r\n🐙b', 'tail'], origin: 'pointer', age: 0, next: [2, 5]},
    {name: 'composition keeps a secondary caret at a stored LF after CR', lines: ['🐙\r', 'tail'], composing: true, old: [[3, 3], [5, 5]], main: 1, next: [6, 6]},
];

function run(spec) {
    const old = spec.old ?? [[0, 0]], main = spec.main ?? 0;
    const selection = EditorSelection.create(old.map(([a, h]) => EditorSelection.range(a, h)), main);
    const atomSet = RangeSet.of((spec.atoms ?? []).map(([from, to]) => new RangeValue().range(from, to)));
    let atomCalls = 0, inputCalls = 0;
    const transactions = [], source = spec.lines ? Text.of(spec.lines) : doc;
    const view = new EditorView({
        doc: source, selection, parent: document.body,
        extensions: [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(!!spec.readOnly),
            spec.separator ? EditorState.lineSeparator.of(spec.separator) : [],
            EditorView.editable.of(!spec.noneditable), EditorView.atomicRanges.of(() => { atomCalls++; return atomSet; }),
            EditorView.inputHandler.of(() => { inputCalls++; return false; })],
        dispatchTransactions(trs, target) {
            for (const tr of trs) if (tr.selection) {
                if (tr.docChanged) throw Error('selection observation edited the document');
                transactions.push({event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView,
                    ranges: tr.selection.ranges.map(r => [r.anchor, r.head, r.assoc]), main: tr.selection.mainIndex});
            }
            target.update(trs);
        },
    });
    try {
        if (!spec.noneditable) {
            view.focus();
            if (!view.hasFocus) throw Error('could not focus editor');
        }
        // Force a flush even for the unfocused editable control. The selectionchange
        // listener can decline this before the observed-selection planner sees it.
        if (spec.unfocused) Object.defineProperty(view, 'hasFocus', {value: false});
        if (spec.composing) view.inputState.composing = 0;
        if (spec.origin) {
            view.inputState.lastSelectionOrigin = spec.origin === 'pointer' ? 'select.pointer' : 'select';
            view.inputState.lastSelectionTime = 1000 - spec.age;
        }
        const [a, h] = spec.next.map(pos => view.domAtPos(pos));
        document.getSelection().setBaseAndExtent(a.node, a.offset, h.node, h.offset);
        const now = Date.now;
        let handled;
        try {
            Date.now = () => 1000;
            handled = view.observer.flush();
        } finally {
            Date.now = now;
        }
        if (inputCalls || transactions.length !== Number(handled)) throw Error(`unexpected dispatch: ${spec.name}`);
        return {...spec, doc: source.toString(), old, main, atomCalls, result: transactions[0] ?? null};
    } finally {
        view.destroy();
    }
}

globalThis.nativeSupport = cases.map(spec => JSON.stringify(run(spec)));
