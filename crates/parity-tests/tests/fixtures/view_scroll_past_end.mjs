import {Compartment, EditorState} from '@codemirror/state';
import {EditorView, scrollPastEnd} from '@codemirror/view';

const records = [];
const compartment = new Compartment();
const source = 'a😀\r\nβ\r\nlast';
const view = new EditorView({doc: source, parent: document.body, extensions: [
    EditorState.lineSeparator.of('\r\n'),
    compartment.of(scrollPastEnd()),
    EditorView.theme({
        '.cm-content': {lineHeight: '20px', paddingTop: '4px'},
        '.cm-scroller': {width: '360px', height: '140px'},
    }),
]});

function capture(step, read = true) {
    view.measure();
    const style = view.contentDOM.style.paddingBottom;
    records.push(JSON.stringify({
        step, read, source: view.state.sliceDoc(),
        height: view.scrollDOM.clientHeight, lineHeight: view.defaultLineHeight,
        topPadding: view.documentPadding.top, bottomPadding: style ? parseFloat(style) : null,
    }));
}

function height(value) {
    view.scrollDOM.style.height = `${value}px`;
}

capture('measured');
height(12);
capture('too short');
view.dispatch({effects: compartment.reconfigure([scrollPastEnd(), scrollPastEnd()])});
capture('retained install');
view.dispatch({effects: compartment.reconfigure([])});
capture('unobserved removal', false);
view.dispatch({effects: compartment.reconfigure(scrollPastEnd())});
capture('reinstalled too short');
height(90);
capture('remeasured');
height(12);
capture('too short again');
view.dispatch({effects: compartment.reconfigure([])});
capture('observed removal');
view.dispatch({effects: compartment.reconfigure(scrollPastEnd())});
capture('reinstalled after read');
view.destroy();
globalThis.nativeSupport = records;
