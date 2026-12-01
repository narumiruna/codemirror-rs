import {basicSetup, EditorView} from 'codemirror';
import {undoDepth} from '@codemirror/commands';

const source = '🦀 a';
const view = new EditorView({
    doc: source, selection: {anchor: source.length}, parent: document.body, extensions: [basicSetup],
});
const events = [];
const signals = [];
for (const name of ['compositionstart', 'compositionupdate', 'compositionend', 'input']) {
    view.contentDOM.addEventListener(name, event => {
        signals.push({name, data: event.data, kind: event.inputType, trusted: event.isTrusted});
    });
}
const byte = (text, end) => new TextEncoder().encode(text.slice(0, end)).length;
const trustedInput = data => signals.some(signal => signal.kind === 'insertCompositionText' && signal.trusted && signal.data === data);
function report(label) {
    view.observer.flush();
    view.measure();
    const doc = view.state.doc.toString();
    const {anchor,head} = view.state.selection.main;
    let mark = '-';
    if (label === 'preedit') {
        const update = signals.findLast(signal => signal.name === 'compositionupdate');
        if (!update?.trusted || update.data !== '´' || !view.composing || !trustedInput('´')) {
            throw Error(`expected trusted preedit: ${JSON.stringify(signals)}`);
        }
        mark = `${byte(doc,head - update.data.length)}..${byte(doc,head)}`;
    } else if (label === 'commit' && (!trustedInput('é') || !signals.some(signal => signal.name === 'compositionend' && signal.data === 'é'))) {
        throw Error(`expected composition commit: ${JSON.stringify(signals)}`);
    }
    events.push(`event=${label} text=${doc} anchor=${byte(doc,anchor)} head=${byte(doc,head)} undo=${undoDepth(view.state)} mark=${mark}`);
}
view.focus();
report('f1');
let done;
const finished = new Promise(resolve => { done = resolve; });
globalThis.imeOracle = {report, finish() { report('z'); done(); }};
await finished;
view.destroy();
globalThis.nativeSupport = events;
