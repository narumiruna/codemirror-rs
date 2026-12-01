// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {linter, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', {fatal: true});

function trace(name, source, diagnostics, inputs) {
    const view = new EditorView({doc: source, extensions: [linter(null)], parent: document.body});
    const units = byte => decoder.decode(encoder.encode(view.state.doc.toString()).slice(0, byte)).length;
    const bytes = unit => encoder.encode(view.state.sliceDoc(0, unit)).length;
    view.dispatch(setDiagnostics(view.state, diagnostics.map(([message, from, to]) => ({
        message, severity: 'warning', from: units(from), to: units(to),
    }))));
    openLintPanel(view);
    const list = view.dom.querySelector('.cm-panel-lint ul');
    const steps = inputs.map(input => {
        if (input.row) {
            [...list.children].find(row => row.textContent === input.row).click();
        } else if (input.key) {
            const keyCode = {ArrowDown: 40, Home: 36, End: 35}[input.key];
            list.dispatchEvent(new KeyboardEvent('keydown', {key: input.key, keyCode, bubbles: true, cancelable: true}));
        } else if (input.edit) {
            const [from, to, insert] = input.edit;
            view.dispatch({changes: {from: units(from), to: units(to), insert}});
        }
        const active = [];
        for (const decorations of view.state.facet(EditorView.decorations)) {
            if (typeof decorations === 'function') continue;
            decorations.between(0, view.state.doc.length, (from, to, mark) => {
                if (mark.spec.class?.split(' ').includes('cm-lintRange-active')) {
                    active.push([bytes(from), bytes(to)]);
                }
            });
        }
        const {anchor, head} = view.state.selection.main;
        return {...input, selection: [bytes(anchor), bytes(head)], active,
            selected: list.querySelector('[aria-selected=true]')?.textContent ?? null,
            rows: [...list.children].map(row => row.textContent)};
    });
    view.destroy();
    return JSON.stringify({name, source, diagnostics, steps});
}

globalThis.nativeSupport = [
    trace('point in a later layer', '😀abcd tail', [['span', 4, 8], ['point', 6, 6], ['tail', 9, 13]], [
        {step: 'initial selection stops at the unrelated tail marker'},
        {edit: [6, 6, '🦀'], step: 'mapping revisits the span and ends at the stored point'},
        {key: 'ArrowDown', step: 'move to the tail in the first layer'},
        {row: 'span', step: 'click selects only through the final matching marker'},
        {key: 'End', step: 'select the point in the last layer'},
        {key: 'Home', step: 'keyboard selection also ends at the stored point'},
        {edit: [0, 0, 'é'], step: 'remap the clipped selection in byte coordinates'},
    ]),
    trace('overlap with a shared start point', 'abcdefghij', [['base', 0, 6], ['target', 2, 5], ['point', 2, 2]], [
        {step: 'without an unrelated first layer marker, the base ends at the point'},
        {row: 'target', step: 'the first span and final point produce a caret only'},
        {edit: [2, 2, 'XY'], step: 'after-mapped start skips the unmoved point'},
        {row: 'base', step: 'base selection still ends at the later-layer point'},
        {row: 'point', step: 'the shared point remains independently selectable'},
    ]),
    trace('ordinary overlap without a point', 'abcdefghij', [['base', 0, 6], ['target', 2, 5]], [
        {step: 'initial selection includes all base segments'},
        {row: 'target', step: 'select just the target'},
        {row: 'base', step: 'explicit selection includes all base segments'},
    ]),
];
