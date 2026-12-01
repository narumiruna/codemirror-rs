// node view_history_steps.mjs <archive-root> > view_history_steps.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'view-history-steps-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Transaction, StateEffect} = await load('@codemirror/state');
    const {history, undo, redo, undoSelection, redoSelection, invertedEffects, undoDepth, redoDepth} = await load('@codemirror/commands');
    const mark = StateEffect.define();
    for (const [name, raw, events] of [
        ['text replay and reversible effects', 'a😀\r\nβ\rlast', [
            ['edit', 1, 3, '猫', 0, 100, 'forward'], ['undo'], ['redo'],
        ]],
        ['selection steps keep the document unchanged', 'a😀\r\nβ', [
            ['select', 1, 100], ['select', 3, 1000],
            ['undoSelection'], ['undoSelection'], ['redoSelection'], ['redoSelection'],
        ]],
        ['selection command falls back to a text step', 'a\r\nb', [
            ['edit', 0, 1, 'x', 0, 100], ['undoSelection'], ['redoSelection'],
        ]],
        ['no history emits no transaction', 'empty', [['undo'], ['redo']]],
    ]) {
        let source = raw, report;
        const view = {
            state: EditorState.create({doc: source, extensions: [history(), invertedEffects.of(tr => tr.effects
                .filter(effect => effect.is(mark)).map(effect => mark.of(effect.value === 'forward' ? 'back' : 'forward')))]}),
            dispatch(tr) {
                const {byteAt} = projectedOffsets(source), edits = [];
                tr.changes.iterChanges((from, to, _a, _b, text) => edits.push([byteAt(from), byteAt(to), text.toString()]), true);
                const after = projectInput(source, tr);
                const positions = projectedOffsets(after).byteAt;
                const main = tr.state.selection.main;
                report = {before: source, after, edits, selection: [positions(main.anchor), positions(main.head)],
                    event: tr.annotation(Transaction.userEvent), timed: typeof tr.annotation(Transaction.time) === 'number',
                    reveal: tr.scrollIntoView, marks: tr.effects.filter(effect => effect.is(mark)).map(e => e.value)};
                source = after;
                view.state = tr.state;
            },
        };
        const steps = [];
        for (const [kind, from, to, insert, head, time, effect] of events) {
            report = null;
            let proposal = null, accepted = true;
            const {byteAt} = projectedOffsets(source);
            if (kind === 'edit') {
                const tr = view.state.update({changes: {from, to, insert}, selection: {anchor: head},
                    effects: effect ? [mark.of(effect)] : [], userEvent: 'input.type', annotations: Transaction.time.of(time)});
                view.dispatch(tr);
                proposal = {edit: [byteAt(from), byteAt(to), insert], head: report.selection[1], time, effect: effect ?? null};
            } else if (kind === 'select') {
                view.dispatch(view.state.update({selection: {anchor: from}, userEvent: 'select', annotations: Transaction.time.of(to)}));
                proposal = {head: byteAt(from), time: to};
            } else {
                accepted = {undo, redo, undoSelection, redoSelection}[kind](view);
            }
            steps.push({kind, proposal, accepted, report, undo: undoDepth(view.state), redo: redoDepth(view.state)});
        }
        console.log(JSON.stringify({name, raw, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
