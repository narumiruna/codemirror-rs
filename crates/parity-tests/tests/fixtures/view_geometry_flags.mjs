// Replay with capture_browser_fixture.mjs and @codemirror/view.
import {StateEffect} from '@codemirror/state';
import {Decoration, EditorView, WidgetType} from '@codemirror/view';

const records = [];
const doc = 'first\nsecond\nthird';
const parent = document.body.appendChild(document.createElement('div'));
const view = new EditorView({doc, parent, extensions: EditorView.updateListener.of(update => {
    records.push({geometry: update.geometryChanged, height: update.heightChanged,
        viewport: update.viewportChanged, focus: update.focusChanged, doc: update.docChanged});
})});
view.dom.style.width = '380px';
view.scrollDOM.style.height = '190px';
view.measure();

function measurements() {
    return {
        scroller: [view.scrollDOM.clientWidth, view.scrollDOM.clientHeight],
        contentWidth: view.contentDOM.getBoundingClientRect().width,
        padding: [view.viewState.paddingTop, view.viewState.paddingBottom],
        scale: [view.scaleX, view.scaleY],
    };
}
function capture(name, kind, change, block = false) {
    records.length = 0;
    change();
    if (kind === 'measure') view.measure();
    return {name, kind, metrics: measurements(), block, updates: [...records],
        viewport: [view.viewport.from, view.viewport.to], ranges: view.visibleRanges.map(({from, to}) => [from, to])};
}
class Block extends WidgetType {
    get estimatedHeight() { return 32; }
    toDOM() {
        const node = document.createElement('div');
        node.style.height = '32px';
        return node;
    }
}
const rows = [{doc, initial: measurements(), viewport: [view.viewport.from, view.viewport.to],
    ranges: view.visibleRanges.map(({from, to}) => [from, to])}];
rows.push(capture('scroller width', 'measure', () => view.dom.style.width = '280px'));
rows.push(capture('scroller height without a block height change', 'measure', () => view.scrollDOM.style.height = '150px'));
rows.push(capture('vertical padding', 'measure', () => view.contentDOM.style.paddingTop = '12px'));
rows.push(capture('same measurement', 'measure', () => {}));
rows.push(capture('scaled box and padding', 'measure', () => view.dom.style.transform = 'scale(1.25)'));
rows.push(capture('block height without an edit', 'block', () => view.dispatch({effects: StateEffect.appendConfig.of(
    EditorView.decorations.of(Decoration.set([Decoration.widget({widget: new Block(), block: true, side: 1}).range(view.state.doc.length)])),
)}), true));
rows.push(capture('same-size document edit', 'edit', () => view.dispatch({changes: {from: 0, to: 1, insert: 'l'}})));
view.destroy();
parent.remove();
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
