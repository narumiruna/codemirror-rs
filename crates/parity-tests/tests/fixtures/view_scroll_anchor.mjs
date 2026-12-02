// Captured with Chrome for Testing 157.0.8103.50, view 6.44.0, and state 6.7.6.
// From the repo root, set archives to an npm archive cache and chrome to a headless
// Chrome executable. Regenerate with these commands:
// fixture=crates/parity-tests/tests/fixtures/view_scroll_anchor
// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs "$archives" "$chrome" @codemirror/view "$fixture.mjs" > "$fixture.jsonl"
// The runner verifies archive integrity. Capture uses one fixed editor scroller
// with native browser anchoring disabled. The Rust replay compares requested
// corrections, not rounded or clamped browser offsets or native host layout.
import {StateEffect} from '@codemirror/state';
import {Decoration, EditorView, WidgetType} from '@codemirror/view';

const doc = Array.from({length: 90}, (_, i) => `row ${i}: 😀β`).join('\n');
const bytes = (text, pos) => new TextEncoder().encode(text.slice(0, pos)).length;
const block = (text, {from, top}) => ({from: bytes(text, from), top});

class Spacer extends WidgetType {
    constructor(height) { super(); this.height = height; }
    get estimatedHeight() { return this.height; }
    toDOM() {
        const elt = document.createElement('div');
        elt.style.height = `${this.height}px`;
        return elt;
    }
}

function run(name, {edit, spacer, bottom, nearBottom, scale = 1, scaleAfter, move, reveal, snapshot, measureOnly}) {
    const parent = document.body.appendChild(document.createElement('div'));
    const view = new EditorView({parent, doc});
    const scroll = view.scrollDOM, state = view.viewState;
    scroll.style.cssText = 'width:330px;height:140px;overflow:auto;overflow-anchor:none;'
        + `transform:scaleY(${scale});transform-origin:top left;`;
    view.contentDOM.style.cssText = 'font:16px/20px monospace;padding:8px 0 4px';
    view.measure();
    scroll.scrollTop = bottom || nearBottom != null ? scroll.scrollHeight - scroll.clientHeight - (nearBottom ?? 0) : 267;
    view.measure();

    const geometry = text => ({
        scrollTop: scroll.scrollTop, scrollHeight: scroll.scrollHeight, clientHeight: scroll.clientHeight,
        scaleY: state.scaleY, heightMapHeight: state.heightMap.height,
        paddingTop: state.paddingTop, viewportFrom: bytes(text, state.viewport.from),
        firstViewportBlock: block(text, state.viewportLines[0]),
    });
    const before = geometry(doc);
    const pinnedLine = state.lineBlockAtHeight;
    const effects = [];
    if (spacer != null) effects.push(StateEffect.appendConfig.of(EditorView.decorations.of(Decoration.set([
        Decoration.widget({widget: new Spacer(spacer), block: true, side: -1}).range(0),
    ]))));
    if (reveal) effects.push(EditorView.scrollIntoView(0, {y: 'start'}));
    if (snapshot) effects.push(view.scrollSnapshot());
    const changes = edit?.(view.state.doc, pinnedLine.call(state, state.scrollOffset + 12 - state.paddingTop));
    let probe;
    state.lineBlockAtHeight = function(height) {
        const result = pinnedLine.call(this, height);
        if (probe) throw new Error(`repeated update probe: ${name}`);
        probe = {height, block: block(doc, result)};
        return result;
    };
    if (!measureOnly) view.dispatch({changes, effects});
    state.lineBlockAtHeight = pinnedLine;
    const newDoc = view.state.doc.toString();
    const anchor = state.scrollAnchorHeight < 0 || state.scrollAnchorPos < 0 ? null : bytes(newDoc, state.scrollAnchorPos);
    let measurePos = state.scrollAnchorPos;
    if (move != null) scroll.scrollTop += move;
    if (scaleAfter != null) scroll.style.transform = `scaleY(${scaleAfter})`;
    const preMeasure = geometry(newDoc);
    let measureProbe, measured = false;
    const pinnedAnchorAt = state.scrollAnchorAt;
    const pinnedMeasure = state.measure;
    state.scrollAnchorAt = function(offset) {
        if (measured) return pinnedAnchorAt.call(this, offset);
        const previousLine = state.lineBlockAtHeight;
        state.lineBlockAtHeight = function(height) {
            const result = previousLine.call(this, height);
            measureProbe = {height, block: block(newDoc, result)};
            return result;
        };
        try {
            const result = pinnedAnchorAt.call(this, offset);
            measurePos = result.from;
            return result;
        } finally {
            state.lineBlockAtHeight = previousLine;
        }
    };
    state.measure = function() {
        measured = true;
        return pinnedMeasure.call(this);
    };
    // In the absence of a transaction anchor the measure loop may select
    // the bottom directly, without calling scrollAnchorAt.
    if (measureOnly) measurePos = -1;

    // Include a real request to make even an unchanged measured viewport run
    // the write/scroll phase. Save the first stable round, before scroll writes.
    let layout;
    view.requestMeasure({read() {
        layout = {
            scaleY: state.scaleY, heightMapHeight: state.heightMap.height,
            anchor: measurePos < 0 ? null : bytes(newDoc, measurePos),
            anchorTop: measurePos < 0 ? null : state.lineBlockAt(measurePos).top,
        };
    }});
    const {get, set} = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollTop');
    const writes = [];
    let explicit = false;
    const pinnedReveal = view.docView.scrollIntoView;
    view.docView.scrollIntoView = function(target) {
        explicit = true;
        try { return pinnedReveal.call(this, target); }
        finally { explicit = false; }
    };
    Object.defineProperty(scroll, 'scrollTop', {configurable: true,
        get() { return get.call(this); },
        set(value) {
            writes.push({before: get.call(this), value, scrollHeight: scroll.scrollHeight, explicit});
            set.call(this, value);
        },
    });
    view.measure();
    const actual = scroll.scrollTop;
    view.destroy();
    parent.remove();
    return {name, before, probe, changes: changes && {from: bytes(doc, changes.from),
        to: bytes(doc, changes.to ?? changes.from), insert: changes.insert ?? ''},
        anchor, preMeasure, measureProbe, layout, writes, actual, reveal, snapshot, measureOnly};
}

const rows = [
    run('insert rows above the anchor', {edit: () => ({from: 0, insert: 'é\n二\n'})}),
    run('map a deleted anchor to the start of the edit', {edit: (doc, block) => ({
        from: doc.lineAt(block.from).from - 2, to: doc.lineAt(block.from).to, insert: 'é',
    })}),
    run('map a block anchor before an insertion at its start', {edit: (_, block) => ({from: block.from, insert: 'new\n'})}),
    run('anchor to the document bottom on append', {bottom: true, edit: doc => ({from: doc.length, insert: '\nnew\nlast'})}),
    run('three pixels from the bottom still sticks', {nearBottom: 3, edit: doc => ({from: doc.length, insert: '\nlast'})}),
    run('four pixels from the bottom does not stick', {nearBottom: 4, edit: doc => ({from: doc.length, insert: '\nlast'})}),
    run('a scaled block change applies unscaled scroll movement', {scale: 1.5, spacer: 25}),
    run('a scale change normalizes both block tops', {scale: 1.5, scaleAfter: 2, spacer: 25}),
    run('a one-pixel scroll at double scale re-anchors from pre-measure estimates', {scale: 2, move: 1, spacer: 25}),
    run('a measurement-only pass can initialize a block anchor', {measureOnly: true, scale: 1.5, scaleAfter: 2}),
    run('scaled measurement-only bottom uses the measure-loop reference', {measureOnly: true, scale: 2, bottom: true}),
    run('exactly one pixel of growth does not adjust', {spacer: 1}),
    run('a one-pixel scroll does not discard the anchor', {move: 1, spacer: 25}),
    run('a two-pixel user scroll discards the old anchor', {move: 2, spacer: 25}),
    run('explicit reveal wins over anchoring', {reveal: true, spacer: 25}),
    run('explicit snapshot wins over anchoring', {snapshot: true, spacer: 25}),
];
globalThis.nativeSupport = [{doc}, ...rows].map(row => JSON.stringify(row));
