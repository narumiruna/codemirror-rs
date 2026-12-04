// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs and @codemirror/merge.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';

const separator = '\r\n';
const template = ['A', 'B'].map(side => `lead 😀\nleft ${side}\n{pad}marker dog\n{pad}right ${side}\nfinish`);
const pad = 'shared α-12\n', repeat = 100;
const docs = template.map(doc => ({
    doc: doc.replaceAll('{pad}', pad.repeat(repeat)).replaceAll('\n', separator),
    extensions: EditorState.lineSeparator.of(separator),
}));
const pair = new MergeView({a: docs[0], b: docs[1], revertControls: 'a-to-b', parent: document.body});
const panes = [pair.a, pair.b];
const encoder = new TextEncoder();
const byte = (view, pos) => encoder.encode(view.state.sliceDoc(0, pos)).length;
const steps = [];
let previous = [], oldChunks = [];

function record(name, {clip = 'full', edit = null, config = []} = {}) {
    for (const settings of config) pair.reconfigure(settings);
    const viewport = panes.map((pane, i) => {
        const tail = pair.chunks.at(-1);
        const from = clip === 'tail' ? (i === 0 ? tail.fromA : tail.fromB) : 0;
        const to = clip === 'hidden' ? 0 : pane.state.doc.length;
        return {from, to};
    });
    const viewports = viewport.map(({from, to}, i) => [byte(panes[i], from), byte(panes[i], to)]);
    for (const [i, view] of panes.entries()) {
        Object.defineProperty(view, 'viewport', {configurable: true, value: viewport[i]});
    }
    if (pair.revertDOM) pair.updateRevertButtons();
    const elements = [...(pair.revertDOM?.children ?? [])];
    const buttons = elements.map(button => {
        const index = Number(button.dataset.chunk);
        const {fromA, fromB} = pair.chunks[index];
        return [index, previous.indexOf(button), byte(pair.a, fromA), byte(pair.b, fromB),
            parseFloat(button.style.top), button.textContent];
    });
    const retained = pair.chunks.map(chunk => oldChunks.findIndex(old => old.changes === chunk.changes));
    steps.push({name, edit, config, viewports, buttons, retained});
    previous = elements;
    oldChunks = pair.chunks;
}

function edit(needle, insert) {
    const from = pair.a.state.doc.toString().indexOf(needle), to = from + needle.length;
    if (from === -1) throw Error(`missing edit target: ${needle}`);
    insert = insert.replaceAll('\n', separator);
    const bytes = [byte(pair.a, from), byte(pair.a, to), insert];
    pair.a.dispatch({changes: {from, to, insert}});
    return bytes;
}

try {
    Object.defineProperty(pair.a, 'lineBlockAt', {value(pos) {
        return {top: pair.a.state.doc.lineAt(pos).number * 20 + 0.5};
    }});
    record('initial');
    record('insert a chunk before a retained chunk', {edit: edit('dog', 'lions 🦁')});
    record('shift the retained chunk at the same index', {edit: edit('lions 🦁', 'cats 🐱\nadded 🦁')});
    record('scroll to retained tail', {clip: 'tail'});
    record('scroll away', {clip: 'hidden'});
    record('return to tail', {clip: 'tail'});
    record('reverse orientation', {config: [{orientation: 'b-a'}]});
    record('switch destination', {config: [{revertControls: 'b-to-a'}]});
    record('toggle orientation before measuring', {config: [{orientation: 'a-b'}, {orientation: 'b-a'}]});
    record('disable controls', {config: [{revertControls: null}]});
    record('enable controls again', {config: [{revertControls: 'b-to-a'}]});

    if (steps[1].retained[2] !== 1 || steps[2].retained[2] !== 2 ||
        steps[2].buttons[2][2] === steps[1].buttons[2][2] || steps[2].buttons[2][4] === steps[1].buttons[2][4]) {
        throw Error('expected the retained tail chunk to move and its button top to change');
    }
    const reuse = steps.map(({buttons}) => buttons.map(button => button[1]));
    const expected = [[-1, -1], [0, 1, -1], [0, 1, 2], [2], [], [-1], [-1, -1, -1],
        [-1, -1, -1], [-1, -1, -1], [], [-1, -1, -1]];
    if (JSON.stringify(reuse) !== JSON.stringify(expected)) throw Error(`button reuse: ${JSON.stringify(reuse)}`);
    globalThis.nativeSupport = [JSON.stringify({template, pad, repeat, separator, steps})];
} finally {
    pair.destroy();
}
