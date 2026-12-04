// node crates/parity-tests/tests/fixtures/utf16_fold_commands.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-fold-command.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorSelection, EditorState, StateEffect, Text} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {foldAll, foldCode, foldEffect, foldedRanges, foldKeymap, foldService, foldState,
        toggleFold, unfoldAll, unfoldCode, unfoldEffect} = await load('@codemirror/language');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const doc = Text.of(['p😀{', 'inner\ud800', '}', 'next{', 'more', '}', '']);
    const phrases = {'Folded lines': 'F\ud800', 'Unfolded lines': 'U\udc00', to: '~'};
    let lookups = [], probes = [], effects = [];
    let state = EditorState.create({doc, selection: EditorSelection.create([2, 3, 21].map(p => EditorSelection.cursor(p))),
        extensions: [EditorState.allowMultipleSelections.of(true), EditorState.phrases.of(phrases),
            foldService.of((_state, from, to) => {
                probes.push([from, to]);
                return from === 0 ? {from: 2, to: 13} : from === 14 ? {from: 16, to: 26} : null;
            })]});
    const fields = {folds: foldState};
    console.log(JSON.stringify({lines: doc.toJSON().map(units), phrases: Object.entries(phrases).map(([key, s]) => [key, units(s)]),
        bindings: foldKeymap.map(({key, mac}) => [key, mac ?? null])}));
    function apply(spec) {
        for (const effect of spec.effects) {
            if (effect.is(EditorView.announce)) effects.push(['announce', units(effect.value)]);
            else if (effect.is(StateEffect.appendConfig)) effects.push(['install']);
            else if (effect.is(foldEffect) || effect.is(unfoldEffect)) effects.push([
                effect.is(foldEffect) ? 'fold' : 'unfold', effect.value.from, effect.value.to]);
            else throw new Error('Unexpected fold effect');
        }
        state = state.update(spec).state;
    }
    for (const [name, command, select] of [
        ['fold-code', foldCode], ['unfold-code', unfoldCode], ['toggle-container', toggleFold, [7]],
        ['fold-all', foldAll], ['unfold-all', unfoldAll], ['toggle-at-empty-eof', toggleFold, [27]],
        ['unfold-empty', unfoldCode], ['fold-second', foldCode, [14, 15]],
    ]) {
        if (select) state = state.update({selection: EditorSelection.create(select.map(p => EditorSelection.cursor(p)))}).state;
        const blocks = [];
        for (let n = 1; n <= state.doc.lines; n++) {
            const line = state.doc.line(n);
            blocks.push([line.from, line.to]);
        }
        for (let cursor = foldedRanges(state).iter(); cursor.value; cursor.next()) {
            const first = blocks.findIndex(([from, to]) => from <= cursor.from && cursor.from <= to);
            const last = blocks.findIndex(([from, to]) => from <= cursor.to && cursor.to <= to);
            blocks.splice(first, last - first + 1, [blocks[first][0], blocks[last][1]]);
        }
        const chosen = state.selection.ranges.map(r => r.head);
        lookups = []; probes = []; effects = [];
        const accepted = command({get state() { return state; },
            lineBlockAt(pos) {
                lookups.push(pos);
                const [from, to] = blocks.find(([from, to]) => from <= pos && pos <= to);
                return {from, to};
            }, dispatch: apply});
        console.log(JSON.stringify({name, select, chosen, blocks, accepted, lookups, probes, effects,
            folds: state.toJSON(fields).folds ?? null, final: state.selection.ranges.map(r => r.head)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
