// Capture with capture_browser_fixture.mjs, headless Chromium, and the codemirror 6.0.2 pin (view 6.44.0).
import {EditorSelection, Transaction} from '@codemirror/state';
import {EditorView, basicSetup, minimalSetup} from 'codemirror';

const cases = [
    {name: 'minimal typing after emoji', preset: 'minimal', doc: 'a😀b', ranges: [[3, 3]], main: 0, text: 'é'},
    {name: 'basic typing at multiple ranges', preset: 'basic', doc: 'a😀b\ncéde', ranges: [[4, 1], [6, 8]], main: 1, text: '💡'},
    {name: 'basic deleting selected text', preset: 'basic', doc: 'a😀b cd', ranges: [[1, 3], [6, 4]], main: 0, text: '', command: 'delete'},
];
const describe = ({anchor, head, assoc}) => [anchor, head, assoc];

function run(spec) {
    const input = [], dispatched = [], scroll = [];
    const ranges = spec.ranges.map(([anchor, head]) => EditorSelection.range(anchor, head));
    const view = new EditorView({
        doc: spec.doc, selection: EditorSelection.create(ranges, spec.main), parent: document.body,
        extensions: [spec.preset === 'basic' ? basicSetup : minimalSetup,
            EditorView.scrollHandler.of((_, range) => { scroll.push(describe(range)); return true; })],
        dispatchTransactions(trs, target) {
            for (const tr of trs) if (tr.isUserEvent('input.type')) {
                dispatched.push({event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView,
                    selection: tr.selection.ranges.map(describe)});
            }
            target.update(trs);
        },
    });
    try {
        view.focus();
        view.measure();
        if (!view.hasFocus) throw Error('editor does not have focus');
        view.contentDOM.addEventListener('input', event => input.push([event.isTrusted, event.inputType]));
        if (!document.execCommand(spec.command ?? 'insertText', false, spec.text)) throw Error('browser did not edit content');
        // Consume the real DOM edit before measuring the queued caret reveal.
        view.observer.flush();
        view.measure();
        if (input.length !== 1 || !input[0][0] || dispatched.length !== 1 || scroll.length !== 1) {
            throw Error(`unexpected input for ${spec.name}: ${JSON.stringify({input, dispatched, scroll})}`);
        }
        return {...spec, result: {dispatched: dispatched[0], reveal: scroll[0], doc: view.state.doc.toString(),
            selection: view.state.selection.ranges.map(describe), main: view.state.selection.mainIndex}};
    } finally {
        view.destroy();
    }
}

globalThis.nativeSupport = cases.map(spec => JSON.stringify(run(spec)));
