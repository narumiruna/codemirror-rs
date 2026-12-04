// Capture with capture_browser_fixture.mjs and @codemirror/merge,@codemirror/view.
// Pinned versions: merge 6.13.0, view 6.44.0.
import {getOriginalDoc, originalDocChangeEffect, uncollapseUnchanged, unifiedMergeView} from '@codemirror/merge';
import {ChangeSet, Compartment, EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const units = string => Array.from({length: string.length}, (_, i) => string.charCodeAt(i));
const lines = doc => doc.toJSON().map(units);
const context = {margin: 1, minSize: 2};
const zero = {margin: 0, minSize: 1};
const draft = ['p😀\ud800\r\nraw', 'prefix', 'before', 'new alpha', 'after', 'middle',
    'middle \udc00', 'before beta', 'new beta', 'context', 'tail', 'last \ud800', ''];
const original = draft.map(line => line.replace('new ', 'old '));
const snapshots = [];

function run(name, a, b, collapse, scenario) {
    const slot = new Compartment();
    const make = settings => settings === 'remove' ? [] : unifiedMergeView({
        original: Text.of(a), collapseUnchanged: settings, gutter: false, mergeControls: false,
    });
    let extension = make(collapse);
    const view = new EditorView({doc: Text.of(b), parent: document.body, extensions: [
        slot.of(extension),
        EditorState.changeFilter.of(tr => !tr.isUserEvent('blocked')),
    ]});
    let installed = true;
    const read = () => {
        const {state} = view, hidden = [];
        for (const set of state.facet(EditorView.decorations)) {
            if (typeof set !== 'function') set.between(0, state.doc.length, (from, to, deco) => {
                if (deco.spec.widget?.type === 'collapsed-unchanged-code') hidden.push([from, to]);
            });
        }
        return {docs: [installed ? lines(getOriginalDoc(state)) : null, lines(state.doc)], hidden};
    };
    const initial = read(), steps = [];
    const edit = ([from, to, insert]) => ({from, to, insert: Text.of(insert)});
    const encode = ([from, to, insert]) => [from, to, insert.map(units)];
    try {
        scenario({
            pos: (line, side = 'b') => (side === 'b' ? view.state.doc : getOriginalDoc(view.state)).line(line).from,
            eof: () => view.state.doc.length,
            step({a = [], b = [], expand = [], blocked = false, reconfigure} = {}) {
                const effects = expand.map(at => uncollapseUnchanged.of(at));
                if (a.length) effects.push(originalDocChangeEffect(view.state,
                    ChangeSet.of(a.map(edit), getOriginalDoc(view.state).length)));
                if (reconfigure !== undefined) {
                    if (reconfigure !== 'same') {
                        extension = make(reconfigure);
                        installed = reconfigure !== 'remove';
                    }
                    effects.push(slot.reconfigure(extension));
                }
                view.dispatch({changes: b.map(edit), effects, userEvent: blocked ? 'blocked' : undefined});
                steps.push({a: a.map(encode), b: b.map(encode), expand, blocked, reconfigure, ...read()});
            },
            mergeExpand(at, from, insert) {
                view.dispatch({effects: uncollapseUnchanged.of(at)}, {changes: edit([from, from, insert])});
                steps.push({b: [encode([from, from, insert])], expand: [at], merged: true, ...read()});
            },
        });
        snapshots.push(JSON.stringify({name, collapse, initial, steps}));
    } finally {
        view.destroy();
    }
}

run('default context and minimum on both ends',
    ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'old', 'h', 'i', 'j', 'k', 'l', 'm'],
    ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'new', 'h', 'i', 'j', 'k', 'l', 'm'], {}, () => {});
run('shift, expand at the new start, map effects in merged specs', original, draft, context,
    ({pos, step, mergeExpand}) => {
        step({expand: [2]}); // Between the two surrogate units, not at the range start.
        const tail = pos(11), edit = pos(9) + 4;
        step({b: [[edit, edit, ['🦀']]], expand: [tail]});
        step({expand: [pos(11)]});
        mergeExpand(pos(6), pos(4) + 4, ['\ud800', 'draft']);
        step({reconfigure: 'same'});
        step({reconfigure: context});
    });
run('prune on final editor/original chunks without refolding', original, draft, context,
    ({pos, step}) => {
        const head = pos(2), middle = pos(7, 'a');
        step({b: [[head, head, ['edit ']]]});
        step({a: [[middle, middle, ['base ']]]});
        step({a: [[pos(2, 'a'), pos(2, 'a'), ['edit ']]], b: [[pos(7), pos(7), ['base ']]]});
        step({expand: [pos(11)]});
    });
run('vetoed editor edit maps effect back to the accepted start', original, draft, context,
    ({pos, step}) => {
        step({b: [[pos(9), pos(9), ['\udc00']]], expand: [pos(11) + 1], blocked: true});
        step({b: [[pos(2), pos(2), ['blocked']]], blocked: true});
    });
run('inclusive mapping, final chunks only, and zero-width ranges', ['😀', 'x\n\r\ud800'],
    ['😀', 'x\n\r\ud800'], zero, ({eof, step}) => {
        const edges = [[0, 0, ['\ud800']], [eof(), eof(), ['', '\udc00']]];
        step({a: edges, b: edges});
        const deleteAll = [[0, eof(), ['']]];
        step({a: deleteAll, b: deleteAll});
        const point = [[0, 0, ['\ud800\udc00', '']]];
        step({a: point, b: point});
        step({expand: [0, 0, 2]});
    });
run('zero-width range drops when the unit before it is deleted', ['before', 'old', 'context', ''],
    ['before', 'new', 'context', ''], {margin: 1, minSize: 1}, ({eof, step}) => {
        const removeBreak = [[eof() - 1, eof(), ['']]];
        step({a: removeBreak, b: removeBreak});
    });
run('zero margin is unpruned initially but pruned on reinstall', original, draft, zero,
    ({pos, step}) => {
        step({expand: [pos(5), pos(10)]});
        step({reconfigure: 'same'});
        step({reconfigure: false});
        step({reconfigure: zero});
        step({reconfigure: 'remove'});
        step({reconfigure: zero});
    });
run('zero margin with a chunk at virtual EOF', ['keep', 'old'], ['keep', 'new'], zero,
    ({step}) => {
        step({reconfigure: zero});
        step({reconfigure: context});
    });
run('disabled by default; literal LF is not a stored break', ['\ud800\n\r\udc00'], ['\ud800\n\r\udc00'], false,
    ({step}) => {
        step({reconfigure: zero});
        step({expand: [0]});
    });

globalThis.nativeSupport = snapshots;
