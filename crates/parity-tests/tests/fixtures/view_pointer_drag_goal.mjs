// Capture with capture_browser_fixture.mjs and @codemirror/view, or load as a local module.
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const doc = 'a😀b cd\r\nnext';
const encoder = new TextEncoder();
const cases = [
    {name: 'single drag changes its goal at the same endpoint', detail: 1, start: [3, -1],
        moves: [[6, 1], [6, -1], [6, -1], [0, -1], [0, 1], [3, 1]]},
    {name: 'double-click drag keeps a zero goal', detail: 2, start: [4, -1], moves: [[9, 1]]},
    {name: 'triple-click drag keeps a zero goal', detail: 3, start: [4, -1], moves: [[9, 1]]},
    {name: 'shift extension keeps the hit association without a goal', detail: 1, shift: true,
        start: [3, -1], moves: [[6, 1]]},
];

function capture({name, detail, shift = false, start, moves}) {
    let hit, fired;
    const view = new EditorView({doc, parent: document.body, extensions: [
        EditorState.lineSeparator.of('\r\n'),
        EditorView.updateListener.of(update => {
            for (const tr of update.transactions) if (tr.isUserEvent('select.pointer')) {
                if (tr.docChanged || tr.scrollIntoView) throw Error('Pointer planning edited or requested reveal');
                fired = true;
            }
        }),
    ]});
    view.posAndSideAtCoords = () => hit;
    const byte = pos => encoder.encode(view.state.sliceDoc(0, pos)).length;
    function send(type, [pos, assoc]) {
        hit = {pos, assoc};
        fired = false;
        // Keep synthetic coordinates outside any native selection rectangles.
        const target = type === 'mousedown' ? view.contentDOM : document;
        target.dispatchEvent(new MouseEvent(type, {
            button: 0, buttons: type === 'mouseup' ? 0 : 1, bubbles: true, cancelable: true,
            detail, shiftKey: shift, clientX: type === 'mousedown' ? -50 : -70, clientY: -50,
        }));
        const range = view.state.selection.main;
        return {at: byte(pos), side: assoc, fired, range: [byte(range.anchor), byte(range.head),
            range.assoc, range.goalColumn ?? null, range.undirectional]};
    }
    try {
        view.focus();
        const steps = [send('mousedown', start), ...moves.map(hit => send('mousemove', hit))];
        send('mouseup', moves.at(-1));
        return {name, doc, detail, shift, steps};
    } finally {
        view.destroy();
    }
}

globalThis.nativeSupport = cases.map(spec => JSON.stringify(capture(spec)));
