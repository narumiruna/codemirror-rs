// Replay with capture_browser_fixture.mjs and the pinned @codemirror/view archives.
import {EditorState, StateEffect, StateField} from '@codemirror/state';
import {Decoration, EditorView, MatchDecorator, ViewPlugin} from '@codemirror/view';

const gap = '-'.repeat(24);
const doc = `lead\n😀a${gap}b\nneedle`;
const hide = StateEffect.define();
const hidden = StateField.define({
    create() { return gapDecoration(doc); },
    update(value, tr) {
        for (const effect of tr.effects) {
            if (effect.is(hide)) return effect.value ? gapDecoration(tr.newDoc.toString()) : Decoration.none;
        }
        return value.map(tr.changes);
    },
    provide: field => EditorView.decorations.from(field),
});

function gapDecoration(text) {
    const from = text.indexOf(gap);
    return Decoration.set([Decoration.replace({}).range(from, from + gap.length)]);
}

const calls = [];
const matcher = new MatchDecorator({
    regexp: /ab|needle/g,
    maxLength: 0,
    decoration(match, view) {
        const role = view.visibleRanges.length === 1 ? 'joined' : 'split';
        calls.push([match[0], role]);
        return Decoration.mark({class: role});
    },
});
const matchPlugin = ViewPlugin.define(view => ({
    decorations: matcher.createDeco(view),
    update(update) {
        this.decorations = matcher.updateDeco(update, this.decorations);
    },
}), {decorations: value => value.decorations});
let updateFlags = null;
const listener = EditorView.updateListener.of(update => {
    updateFlags = [update.viewportChanged, update.viewportMoved];
});
const state = EditorState.create({doc, extensions: [hidden, matchPlugin, listener]});
const view = new EditorView({state, parent: document.body});
const records = [];
const encoder = new TextEncoder();
function record(step) {
    const text = view.state.doc.toString();
    const byte = pos => encoder.encode(text.slice(0, pos)).length;
    const marks = [];
    view.plugin(matchPlugin).decorations.between(0, text.length, (from, to, mark) => {
        marks.push([byte(from), byte(to), mark.spec.class]);
    });
    records.push(JSON.stringify({
        step, doc: text, interval: [byte(view.viewport.from), byte(view.viewport.to)],
        visible: view.visibleRanges.map(({from, to}) => [byte(from), byte(to)]),
        updateFlags, calls: calls.splice(0), marks,
    }));
}

record('initial');
view.dispatch({effects: hide.of(false)});
record('joined by showing');
view.dispatch({effects: hide.of(true)});
record('split by hiding');
view.dispatch({changes: {from: 0, insert: '字'}});
record('mapped split ranges');
const from = view.state.doc.toString().indexOf(gap);
view.dispatch({changes: {from, to: from + gap.length}});
record('joined by deletion');
view.dispatch({});
record('unchanged');
view.destroy();
globalThis.nativeSupport = records;
