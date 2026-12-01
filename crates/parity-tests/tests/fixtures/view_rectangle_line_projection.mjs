// Replay with capture_browser_fixture.mjs and @codemirror/view.
import {EditorState} from '@codemirror/state';
import {EditorView, rectangularSelection} from '@codemirror/view';

const rows = [], encoder = new TextEncoder();
function scenario(name, source, separator, run) {
    let raw = source, hit;
    const steps = [];
    const view = new EditorView({doc: source, parent: document.body, extensions: [
        rectangularSelection(), EditorState.allowMultipleSelections.of(true),
        ...(separator ? [EditorState.lineSeparator.of(separator)] : []),
    ]});
    view.posAtCoords = () => hit;
    view.focus();

    function byteAt(pos) {
        let units = 0, bytes = 0;
        for (const [part] of raw.matchAll(/\r\n|[^]/gu)) {
            if (units === pos) return bytes;
            units += part === '\r\n' ? 1 : part.length;
            bytes += encoder.encode(part).length;
        }
        if (units === pos) return bytes;
        throw new Error(`No byte offset for position ${pos} in ${name}`);
    }
    function at(text, offset) {
        const from = view.state.doc.toString().indexOf(text);
        if (from === -1) throw new Error(`Missing ${text} in ${name}`);
        return from + offset;
    }
    function record(action) {
        const {selection} = view.state;
        steps.push({action, doc: raw, main: selection.mainIndex,
            ranges: selection.ranges.map(range => [byteAt(range.anchor), byteAt(range.head)]),
        });
    }
    function mouse(type, pos) {
        hit = pos;
        const target = type === 'mousedown' ? view.contentDOM : view.dom.ownerDocument;
        target.dispatchEvent(new MouseEvent(type, {
            bubbles: true, cancelable: true, altKey: true, detail: 1,
            buttons: type === 'mouseup' ? 0 : 1, clientX: -50, clientY: -50,
        }));
        if (type !== 'mouseup') record({type, at: byteAt(pos)});
    }
    function insertPrefix(text) {
        raw = text + raw;
        view.dispatch({changes: {from: 0, insert: text}});
        record({type: 'prefix', text});
    }
    try {
        run({at, mouse, insertPrefix});
        mouse('mouseup', hit);
        rows.push(JSON.stringify({name, source, separator, steps}));
    } finally {
        view.destroy();
    }
}

scenario('lone CR and CRLF delimit separate rectangle rows', 'top\r😀cat\r\nslim\nfinish', null, ({at, mouse}) => {
    mouse('mousedown', at('cat', 0));
    mouse('mousemove', at('slim', 3));
    mouse('mousemove', at('top', 2));
});
scenario('map the start line across inserted lone CR breaks', 'head\r\nwxyz\rkeep\nlast', null, ({at, mouse, insertPrefix}) => {
    mouse('mousedown', at('wxyz', 2));
    insertPrefix('new\r');
    mouse('mousemove', at('last', 3));
    insertPrefix('😀\r');
    mouse('mousemove', at('keep', 1));
});
scenario('an explicit LF keeps lone CR inside a rectangle row', 'top\r😀cat\nslim\nfinish', '\n', ({at, mouse}) => {
    mouse('mousedown', at('cat', 0));
    mouse('mousemove', at('slim', 3));
});

globalThis.nativeSupport = rows;
