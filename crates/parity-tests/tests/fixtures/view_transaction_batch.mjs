// Replay through capture_browser_fixture.mjs with @codemirror/view.
import {Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
function offsets(raw) {
    let bytes = 0, original = 0;
    const table = [[bytes, original]];
    for (const part of raw.match(/\r\n|[^]/gu) ?? []) {
        if (part.length === 2 && part !== '\r\n') table.push(null);
        bytes += encoder.encode(part).length;
        original += part.length;
        table.push([bytes, original]);
    }
    return table;
}
function step(tr, raw) {
    const table = offsets(raw), edits = [];
    let after = '', start = 0;
    tr.changes.iterChanges((from, to, _a, _b, insert) => {
        const [a, index] = table[from], [b, end] = table[to];
        const text = insert.toString();
        edits.push([a, b, text]);
        after += raw.slice(start, index) + text;
        start = end;
    }, true);
    after += raw.slice(start);
    const positions = offsets(after);
    const selection = tr.selection ? [positions[tr.selection.main.anchor][0], positions[tr.selection.main.head][0]] : null;
    return {before: raw, after, edits, selection, event: tr.annotation(Transaction.userEvent),
        time: tr.annotation(Transaction.time), reveal: tr.scrollIntoView,
        announce: tr.effects.filter(effect => effect.is(EditorView.announce)).map(effect => effect.value)};
}

const rows = [];
for (const [name, raw, specs] of [
    ['mixed endings and effects', 'a😀\r\nβ\rlast', [
        {edit: [3, 3, '?'], head: 4, reveal: true, announce: ['first']},
        {edit: [0, 1, '猫'], announce: ['last', 'done']},
    ]],
    ['net cancellation still reports the steps', 'xx\r\ny', [
        {edit: [1, 1, '!'], head: 2}, {edit: [1, 2, '']},
    ]],
    ['selection and effects without text edits', 'λa\r\nz', [
        {head: 2}, {announce: ['state only']},
    ]],
    ['empty batch is not an update', 'nothing', []],
]) {
    const reports = [];
    const view = new EditorView({doc: raw, parent: document.body, extensions: [
        EditorView.updateListener.of(update => {
            let source = raw;
            const steps = update.transactions.map(tr => {
                const record = step(tr, source);
                source = record.after;
                return record;
            });
            const before = offsets(raw), after = offsets(source), changed = [];
            update.changes.iterChangedRanges((from, to, a, b) => changed.push([before[from][0], before[to][0], after[a][0], after[b][0]]));
            const main = update.state.selection.main;
            reports.push({steps, changed, final: source, selection: [after[main.anchor][0], after[main.head][0]],
                docChanged: update.docChanged, selectionSet: update.selectionSet,
                announce: steps.flatMap(step => step.announce)});
        }),
    ]});
    let state = view.state, source = raw;
    const proposals = [];
    const transactions = specs.map(({edit, head, reveal = false, announce = []}, index) => {
        const changes = edit && {from: edit[0], to: edit[1], insert: edit[2]};
        const tr = state.update({changes, selection: head == null ? undefined : {anchor: head},
            annotations: [Transaction.time.of(1000 + 600 * index), Transaction.addToHistory.of(false)],
            userEvent: `input.batch.${index}`, effects: announce.map(EditorView.announce.of.bind(EditorView.announce)),
            scrollIntoView: reveal});
        const record = step(tr, source);
        source = record.after;
        state = tr.state;
        proposals.push(record);
        return tr;
    });
    view.update(transactions);
    rows.push({name, raw, proposals, reports});
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
