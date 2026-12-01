// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs and @codemirror/merge.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';

const head = 'old\nshared bridge\nα\r\n';
const changed = 'new\nshared bridge\nα\r\n';
const cases = [
    ['CRLF suffix', [head + '\r\ntail 🍋', changed + '\nb\r\n\r\ntail 🍋']],
    ['LF suffix', [head + '\r\n', changed + '\nadded\n\r\n']],
    ['deletion', [changed + '\nadded\n\r\n', head + '\r\n']],
    ['virtual EOF', ['same\nold 🍎', 'same\nnew 🍋\r\n']],
    ['unequal break', ['same\nα\r\nkeep', 'same\nα\nkeep']],
];

// Split only on LF to keep the original CR bytes in the pinned editor.
const config = raw => ({doc: raw, extensions: EditorState.lineSeparator.of('\n')});
const byte = (raw, units) => new TextEncoder().encode(raw.slice(0, units)).length;
globalThis.nativeSupport = cases.flatMap(([name, raw]) => ['b-to-a', 'a-to-b'].map(destination => {
    const pair = new MergeView({a: config(raw[0]), b: config(raw[1]), revertControls: destination,
        parent: document.body});
    try {
        const views = [pair.a, pair.b];
        if (views.some((view, i) => view.state.sliceDoc() !== raw[i])) throw Error(`bytes: ${name}`);
        const index = pair.chunks.length - 1;
        const tail = pair.chunks[index];
        const bounds = (from, to, i) => [byte(raw[i], from), byte(raw[i], Math.min(views[i].state.doc.length, to))];
        const ranges = pair.chunks.map(ch => [bounds(ch.fromA, ch.toA, 0), bounds(ch.fromB, ch.toB, 1)]);
        const viewports = [tail.fromA, tail.fromB].map((from, i) => {
            const to = views[i].state.doc.length;
            Object.defineProperty(views[i], 'viewport', {value: {from, to}});
            return bounds(from, to, i);
        });
        Object.defineProperty(pair.a, 'lineBlockAt', {value(pos) {
            return {top: pair.a.state.doc.lineAt(pos).number * 20};
        }});
        pair.updateRevertButtons();
        const [button, extra] = pair.revertDOM.children;
        if (!button || extra || Number(button.dataset.chunk) !== index) throw Error(`controls: ${name}`);
        const top = parseFloat(button.style.top);
        const event = new MouseEvent('mousedown', {bubbles: true, cancelable: true});
        if (button.dispatchEvent(event)) throw Error(`revert: ${name}`);
        const applied = views.map(view => view.state.sliceDoc());
        return JSON.stringify({name, raw, destination, index, ranges, viewports, top, applied});
    } finally {
        pair.destroy();
    }
}));
