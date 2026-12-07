// A checked starting selection can produce a result with no main range.
import {EditorSelection, EditorState, Facet, StateField} from '@codemirror/state';
import {EditorView, keymap, runScopeHandlers} from '@codemirror/view';
import {defaultKeymap, history, invertedEffects, undoDepth} from '@codemirror/commands';

const rows = [];
for (const installed of [false, true]) for (const read of [false, true])
    for (const replace of [false, true]) for (const extra of ['none', 'ranges', 'main']) {
        const trace = [], field = StateField.define({create: () => -1, update(_, tr) {
            trace.push(['field', tr.state.selection.mainIndex]);
            return extra === 'main' ? tr.state.selection.main.head : tr.state.selection.ranges.length;
        }});
        const counts = Facet.define();
        const view = new EditorView({parent: document.body, state: EditorState.create({
            doc: 'ab\ncd\nef\ngh\nij', selection: EditorSelection.create([1, 7, 14].map(p => EditorSelection.cursor(p)), 2),
            extensions: [installed ? history() : [], invertedEffects.of(tr => {
                trace.push(['invert', tr.newSelection.mainIndex, tr.state.selection.ranges.length]);
                return [];
            }), extra === 'none' ? [] : [field, counts.from(field, n => n), counts.compute(['selection'], s => s.selection.ranges.length)], EditorState.allowMultipleSelections.of(true), keymap.of(defaultKeymap),
            EditorState.transactionFilter.of(tr => {
                trace.push(['filter', tr.selection.mainIndex]);
                if (read) trace.push(['result', undoDepth(tr.state), tr.state.selection.mainIndex, tr.state.field(field, false) ?? null, tr.state.facet(counts)]);
                return replace ? {selection: {anchor: 1}} : tr;
            }), EditorState.transactionExtender.of(tr => {trace.push(['extend', tr.newSelection.mainIndex]); return null;})]
        })});
        let outcome;
        try { outcome = runScopeHandlers(view, new KeyboardEvent('keydown', {key: 'ArrowDown', altKey: true}), 'editor'); }
        catch (error) { outcome = error.name; }
        rows.push(JSON.stringify({installed, read, replace, extra, trace, outcome, after: view.state.toJSON(), depth: undoDepth(view.state)}));
        view.destroy();
    }
globalThis.nativeSupport = rows;
