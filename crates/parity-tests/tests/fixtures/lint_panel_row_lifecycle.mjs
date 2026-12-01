// Run with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {openLintPanel, setDiagnostics} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', {fatal: true});

function trace(name, source, diagnostics, inputs) {
    const transactions = [];
    const view = new EditorView({doc: source, parent: document.body, extensions: [
        EditorView.updateListener.of(update => {
            for (const tr of update.transactions) {
                transactions.push({selection: !!tr.selection, scroll: tr.scrollIntoView});
            }
        }),
    ]});
    const bytes = units => encoder.encode(view.state.sliceDoc(0, units)).length;
    const units = byte => decoder.decode(encoder.encode(view.state.sliceDoc()).slice(0, byte)).length;
    const publish = entries => view.dispatch(setDiagnostics(view.state, entries.map(([message, from, to]) => ({
        message, from: units(from), to: units(to), severity: 'warning',
    }))));
    publish(diagnostics);
    openLintPanel(view);
    transactions.length = 0;
    const list = view.dom.querySelector('.cm-panel-lint ul');
    const steps = inputs.map(input => {
        let prevented = null;
        if (input.click) {
            [...list.children].find(row => row.textContent === input.click).click();
        } else if (input.key) {
            const keyCode = {Home: 36, ArrowDown: 40, A: 65}[input.key];
            const event = new KeyboardEvent('keydown', {key: input.key, keyCode, bubbles: true, cancelable: true});
            list.dispatchEvent(event);
            prevented = event.defaultPrevented;
        } else if (input.delete) {
            const [from, to] = input.delete.map(units);
            view.dispatch({changes: {from, to}});
        } else if (input.publish) {
            publish(input.publish);
        }
        const {anchor, head} = view.state.selection.main;
        const active = list.getAttribute('aria-activedescendant');
        return {...input, prevented, selection: [bytes(anchor), bytes(head)],
            selected: list.querySelector('[aria-selected=true]')?.textContent ?? null,
            active: [...list.children].find(row => row.id === active)?.textContent ?? null,
            rows: [...list.children].map(row => row.textContent), transactions: transactions.splice(0)};
    });
    view.destroy();
    return JSON.stringify({name, source, diagnostics, steps});
}

const source = '😀 first tail end';
const first = ['first', 5, 10], tail = ['tail', 11, 15], end = ['end', 16, 19];
globalThis.nativeSupport = [
    trace('no active option after deleting the last diagnostic', source, [first, tail], [
        {step: 'initial active option'},
        {step: 'select the last row', click: 'tail'},
        {step: 'remove the selected diagnostic', delete: [11, 15]},
        {step: 'click cannot start selection', click: 'first'},
        {step: 'navigation is consumed without selecting a row', key: 'Home'},
        {step: 'letter without selection is not consumed', key: 'A'},
        {step: 'publication restores selection', publish: [first, ['end', 12, 15]]},
        {step: 'click can now move selection', click: 'end'},
    ]),
    trace('a surviving later diagnostic becomes active', source, [first, tail, end], [
        {step: 'select the middle row', click: 'tail'},
        {step: 'move active option to the next row', delete: [11, 15]},
        {step: 'pointer can still select an earlier row', click: 'first'},
        {step: 'keyboard can still select the last row', key: 'ArrowDown'},
    ]),
];
