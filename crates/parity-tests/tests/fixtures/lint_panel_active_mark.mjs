// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {closeLintPanel, linter, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {EditorSelection, StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const source = '😀ab x y\nz';
const steps = [
    {publish: [['first', 4, 6], ['second', 9, 10], ['newline', 10, 11]]},
    {open: true},
    {cursor: 11},
    {row: 'second'},
    {edit: [0, 0, '🦀']},
    {open: false},
    {open: true},
    {edit: [13, 14, '']},
    {row: 'first'},
    {publish: []},
    {publish: [['new', 8, 10]]},
    {disable: true},
];
const view = new EditorView({doc: source, extensions: [linter(null)], parent: document.body});
const encode = new TextEncoder(), decode = new TextDecoder('utf-8', {fatal: true});
const toUnits = bytes => decode.decode(encode.encode(view.state.doc.toString()).slice(0, bytes)).length;
const toBytes = units => encode.encode(view.state.doc.sliceString(0, units)).length;
for (const step of steps) {
    if (step.publish) {
        view.dispatch(setDiagnostics(view.state, step.publish.map(([message, from, to]) => ({
            message, severity: 'warning', from: toUnits(from), to: toUnits(to),
        }))));
    } else if ('open' in step) {
        (step.open ? openLintPanel : closeLintPanel)(view);
    } else if ('cursor' in step) {
        view.dispatch({selection: EditorSelection.cursor(toUnits(step.cursor))});
    } else if (step.row) {
        const row = [...view.dom.querySelectorAll('.cm-panel-lint [role=option]')]
            .find(item => item.textContent === step.row);
        row.click();
    } else if (step.edit) {
        const [from, to, insert] = step.edit;
        view.dispatch({changes: {from: toUnits(from), to: toUnits(to), insert}});
    } else if (step.disable) {
        view.dispatch({effects: StateEffect.reconfigure.of([])});
    }

    const panel = view.dom.querySelector('.cm-panel-lint');
    step.panel = !!panel;
    step.selected = panel?.querySelector('[aria-selected=true]')?.textContent ?? null;
    step.marks = [];
    for (const decorations of view.state.facet(EditorView.decorations)) {
        if (typeof decorations === 'function') continue;
        decorations.between(0, view.state.doc.length, (from, to, mark) => {
            if (mark.spec.class?.split(' ').includes('cm-lintRange-active')) {
                step.marks.push([toBytes(from), toBytes(to), mark.spec.class, mark.startSide < 0, mark.endSide > 0]);
            }
        });
    }
}
view.destroy();
globalThis.nativeSupport = [JSON.stringify({source, steps})];
