// Run with capture_browser_fixture.mjs, headless Chromium, and the pinned @codemirror/view archives.
import {Compartment} from '@codemirror/state';
import {EditorView, repositionTooltips, showTooltip, tooltips} from '@codemirror/view';

const slot = new Compartment();
const mount = document.body.appendChild(document.createElement('div'));
mount.style.cssText = 'position:absolute;left:0;top:20px;inline-size:320px';
const space = {left: 0, top: 40, right: 320, bottom: 140};
const edges = ({left, top, right, bottom}) => [left, top, right, bottom];
const anchors = {};
const counts = {a: [0, 0], b: [0, 0]};
const nodes = {};
const point = (x, top, bottom) => ({left: x, right: x, top, bottom});
function tooltip(name) {
    return {pos: 0, above: true, create() {
        counts[name][0]++;
        const dom = nodes[name] = document.createElement('div');
        dom.className = 'box-lifetime-probe';
        return {dom, getCoords: () => anchors[name], destroy() { counts[name][1]++; }};
    }};
}
const a = tooltip('a'), b = tooltip('b');
const shown = showTooltip.of(a);
const computed = showTooltip.compute(['doc'], state => state.doc.toString() === 'hide' ? null : a);
const view = new EditorView({doc: 'show', parent: mount, extensions: [
    EditorView.theme({
        '&': {blockSize: '120px'},
        '.cm-tooltip.box-lifetime-probe': {inlineSize: '40px', blockSize: '20px'},
    }),
    tooltips({position: 'fixed', tooltipSpace: () => space}),
    slot.of(shown), showTooltip.of(b),
]});
const rows = [];
function record(name, input = null, doc = null, measure = true) {
    if (input !== null || doc !== null) {
        view.dispatch({effects: input === null ? [] : slot.reconfigure({
            null: showTooltip.of(null), shown, computed,
            updated: showTooltip.of({...a, pos: 1}),
        }[input]), changes: doc === null ? undefined : {from: 0, to: view.state.doc.length, insert: doc}});
    }
    if (measure) {
        repositionTooltips(view);
        view.measure();
    }
    if (!view.inView) throw Error('editor must be visible');
    const placement = name => {
        const box = nodes[name];
        if (!box.isConnected || box.style.top === '-10000px') return null;
        return [parseFloat(box.style.left), parseFloat(box.style.top), box.classList.contains('cm-tooltip-above')];
    };
    rows.push(JSON.stringify({name, input, doc, measure, space: edges(space),
        visible: edges(view.scrollDOM.getBoundingClientRect()), lineHeight: view.defaultLineHeight,
        size: [nodes.b.getBoundingClientRect().width, nodes.b.getBoundingClientRect().height],
        anchors: [anchors.a && edges(anchors.a), edges(anchors.b)],
        lifetimes: [counts.a, counts.b], placements: [placement('a'), placement('b')]}));
}

anchors.a = point(80, 48, 64);
anchors.b = point(240, 48, 64);
record('both boxes flip below');
anchors.a = point(80.5, 82, 98);
anchors.b = point(240.5, 82, 98);
record('new tooltip data keeps live box geometry', 'updated');
anchors.a = null;
record('missing anchor hides but does not remove');
anchors.a = point(80.5, 82, 98);
record('same box after geometry-only hiding');
record('dispatch null without measuring', 'null', null, false);
anchors.a = point(0.75, 82, 98);
record('restored box resets side and left', 'shown');
anchors.a = point(96, 48, 64);
record('switch to computed input and flip below again', 'computed');
record('computed input removes box without measuring', null, 'hide', false);
anchors.a = point(0.75, 82, 98);
record('computed input restores a fresh box', null, 'show');

view.destroy();
mount.remove();
globalThis.nativeSupport = rows;
