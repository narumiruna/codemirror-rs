// Capture using capture_browser_fixture.mjs, @codemirror/lint, and capture_static_browser_driver.mjs.
import {linter, setDiagnostics} from '@codemirror/lint';
import {EditorState, Text} from '@codemirror/state';
import {EditorView, activateHover} from '@codemirror/view';

const units = text => Array.from({length: text.length}, (_, index) => text.charCodeAt(index));
const lines = ['😀abcd', 'tail\ud800'];
const specs = [
    [1, 5, 'span', ['Fix\ud800', 'Ignore']], [2, 3, 'inner', []], [3, 3, 'point', []],
    [7, 8, 'outside', ['Cross']], [1, 5, 'span', ['Fix\ud800', 'Ignore']], [2, 3, 'extra', ['New']],
];
const log = [];
const diagnostics = specs.map(([from, to, message, names], id) => ({from, to, message, severity: 'warning',
    actions: names.map((name, index) => ({name, apply(view, from, to) {
        log.push([id, index, from, to]);
        view.dispatch({selection: {anchor: from, head: to}});
    }})),
}));
const initial = [0, 1, 2, 3];
const shown = [3, 4, 0, 5];
const operations = [
    {at: 1000, row: 2, button: 0, event: 'mousedown'},
    {at: 1099, row: 2, button: 0, event: 'click'},
    {at: 1099, row: 2, button: 1, event: 'click'},
    {at: 1100, row: 2, button: 0, event: 'click'},
    {at: 1120, row: 1, button: 0, event: 'click'},
    {at: 1140, row: 0, button: 0, event: 'mousedown'},
    {edit: [0, 0, 'z']},
    {at: 1200, row: 2, button: 0, event: 'mousedown'},
    {set: [4, 1, 2, 3]},
    {at: 1300, row: 2, button: 0, event: 'click'},
    {set: initial},
    {at: 1399, row: 2, button: 0, event: 'click'},
    {at: 1400, row: 2, button: 0, event: 'click'},
];

const real = Date.now;
let clock = 1000;
Date.now = () => clock;
const view = new EditorView({parent: document.body, state: EditorState.create({doc: Text.of(lines), extensions:
    linter(null, {hideOn: () => false, tooltipFilter: () => shown.map(i => diagnostics[i])}),
})});
try {
    view.dispatch(setDiagnostics(view.state, initial.map(i => diagnostics[i])));
    activateHover(view, 2, 1);
    view.measure();
    const buttons = [...view.dom.querySelectorAll('.cm-tooltip-lint li')].map(row => [...row.querySelectorAll('button')]);
    if (buttons.length !== shown.length) throw Error('missing filtered body rows');
    const buttonNames = buttons.map(row => row.map(button => units(button.textContent)));
    const steps = [];
    for (const operation of operations) {
        if (operation.edit) {
            const [from, to, insert] = operation.edit;
            view.dispatch({changes: {from, to, insert}});
        } else if (operation.set) {
            view.dispatch(setDiagnostics(view.state, operation.set.map(i => diagnostics[i])));
        } else {
            clock = operation.at;
            const event = new MouseEvent(operation.event, {cancelable: true});
            buttons[operation.row][operation.button].dispatchEvent(event);
            if (!event.defaultPrevented) throw Error('unhandled default event');
        }
        steps.push({operation, calls: log.splice(0), result: [view.state.selection.main.anchor, view.state.selection.main.head]});
    }
    globalThis.nativeSupport = [JSON.stringify({lines: lines.map(units),
        specs: specs.map(([from, to, message, names]) => [from, to, units(message), names.map(units)]),
        initial, shown, buttonNames, steps})];
} finally {
    view.destroy();
    Date.now = real;
}
