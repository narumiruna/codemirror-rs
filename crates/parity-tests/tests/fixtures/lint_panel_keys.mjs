// Capture with capture_browser_fixture.mjs and @codemirror/lint (see lint_panel_keys.rs).
import {openLintPanel, setDiagnostics} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const keyCodes = {Escape: 27, Enter: 13, ArrowUp: 38, ArrowDown: 40,
    PageUp: 33, PageDown: 34, Home: 36, End: 35, Tab: 9};
const rows = [];

function run(name, source, inputs, operations) {
    const lineSeparator = source.includes('\r\n') ? '\r\n' : '\n';
    const original = text => text.replaceAll('\n', lineSeparator);
    const raw = source.replaceAll('\r\n', '\n');
    const bytes = text => encoder.encode(original(text)).length;
    const diagnostics = inputs.map(([start, end, message, actions = []]) => ({
        from: bytes(raw.slice(0, start)), to: bytes(raw.slice(0, end)), message, actions,
    }));
    const calls = [], transactions = [];
    const editor = new EditorView({doc: source, parent: document.body, extensions: [
        EditorView.updateListener.of(update => {
            for (const tr of update.transactions) {
                transactions.push({selection: !!tr.selection, scroll: tr.scrollIntoView, changed: tr.docChanged});
            }
        }),
    ]});
    const pos = offset => bytes(editor.state.sliceDoc(0, offset));
    const list = () => editor.dom.querySelector('.cm-panel-lint [role=listbox]');
    const steps = [];
    for (const [step, operation] of operations) {
        calls.length = transactions.length = 0;
        let handled = null, input = operation;
        if (operation.publish != null) {
            const selected = operation.publish ? inputs : inputs.slice(0, 1);
            editor.dispatch(setDiagnostics(editor.state, selected.map(([from, to, message, names = []], row) => ({
                from, to, message, severity: 'warning', actions: names.map((name, index) => ({
                    name,
                    apply(view, start, end) {
                        calls.push({row, index, range: [pos(start), pos(end)], text: original(view.state.sliceDoc(start, end))});
                        view.dispatch({changes: {from: view.state.doc.length, insert: String(index)}});
                    },
                })),
            }))));
        } else if (operation.openPanel) {
            openLintPanel(editor);
        } else if (operation.change) {
            const [from, to, insert] = operation.change;
            input = {change: [pos(from), pos(to), insert]};
            editor.dispatch({changes: {from, to, insert}});
        } else {
            const {key, mod} = operation;
            const keyCode = keyCodes[key] ?? (/^[a-z]$/i.test(key) ? key.toUpperCase().charCodeAt(0) : 0);
            const event = new KeyboardEvent('keydown', {key, keyCode, bubbles: true, cancelable: true,
                ctrlKey: mod === 'control', altKey: mod === 'alt', metaKey: mod === 'meta', shiftKey: mod === 'shift'});
            list().dispatchEvent(event);
            handled = event.defaultPrevented;
        }
        const entries = [...(list()?.querySelectorAll('[role=option]') ?? [])];
        const focus = document.activeElement === list() ? 'panel'
            : document.activeElement === editor.contentDOM ? 'editor' : 'other';
        const {anchor, head} = editor.state.selection.main;
        steps.push({step, ...input, handled,
            doc: original(editor.state.doc.toString()), selection: [pos(anchor), pos(head)],
            open: !!list(), focus, selected: entries.findIndex(item => item.matches('[aria-selected=true]')),
            entries: entries.map(item => [item.querySelector('.cm-diagnosticText').textContent,
                [...item.querySelectorAll('.cm-diagnosticAction')].map(button => button.querySelector('u')?.textContent ?? null)]),
            calls: [...calls], transactions: [...transactions]});
    }
    editor.destroy();
    rows.push({name, source, diagnostics, steps});
}

run('navigation-and-shortcuts', '𐐀 aa\r\nbbb\r\ncccc\r\nend', [
    [3, 5, 'same'], [4, 9, 'same', ['Fix', 'fix', 'Fİx', '🚀 É', 'FAX', 'xAx']], [10, 14, 'tail'], [15, 15, 'point'],
], [
    ['publish while closed', {publish: true}], ['open', {openPanel: true}],
    ['alt ignores movement', {key: 'ArrowDown', mod: 'alt'}],
    ['shift moves to the duplicate message', {key: 'ArrowDown', mod: 'shift'}],
    ['first letter', {key: 'f'}], ['shifted second letter', {key: 'I', mod: 'shift'}],
    ['skip the non-ASCII letter', {key: 'x'}], ['unassigned ASCII key is consumed', {key: 'z'}],
    ['non-ASCII key is not consumed', {key: 'é'}], ['digit is not consumed', {key: '1'}],
    ['map diagnostics through a prefix edit', {change: [0, 0, 'é ']}],
    ['action uses the mapped range', {key: 'a'}], ['page down moves one row', {key: 'PageDown'}],
    ['arrow down selects a point', {key: 'ArrowDown'}], ['page down wraps', {key: 'PageDown'}],
    ['page up wraps', {key: 'PageUp'}], ['arrow up moves one row', {key: 'ArrowUp'}],
    ['home', {key: 'Home'}], ['end', {key: 'End'}], ['end still dispatches on the last row', {key: 'End'}],
    ['meta prevents close', {key: 'Escape', mod: 'meta'}], ['control prevents focus', {key: 'Enter', mod: 'control'}],
    ['enter returns focus only', {key: 'Enter'}], ['reopen focuses without dispatch', {openPanel: true}],
    ['escape closes and focuses', {key: 'Escape'}],
]);

run('empty', 'abc', [], [
    ['open an empty panel', {openPanel: true}], ['empty down is consumed', {key: 'ArrowDown'}],
    ['empty home is consumed', {key: 'Home'}], ['empty end is consumed', {key: 'End'}],
    ['no selected action', {key: 'a'}], ['tab is not consumed', {key: 'Tab'}],
    ['enter still returns focus', {key: 'Enter'}], ['focus panel again', {openPanel: true}],
    ['escape still closes', {key: 'Escape'}],
]);

run('deleted-selection', 'aa xx bbb zz', [[0, 2, 'first'], [6, 9, 'last']], [
    ['publish', {publish: true}], ['open', {openPanel: true}], ['end', {key: 'End'}],
    ['delete last diagnostic', {change: [6, 9, '']}],
    ['do not choose a row from a missing selection', {key: 'Home'}], ['no selected action', {key: 'z'}],
    ['publish the remaining diagnostic', {publish: false}], ['single row wraps and scrolls', {key: 'ArrowUp'}],
]);

run('mapped-marker-layers', '𐐀 aabb tail', [[3, 7, 'span'], [5, 5, 'point'], [8, 12, 'tail']], [
    ['publish', {publish: true}], ['open', {openPanel: true}],
    ['delete the segment that pushed the point to a later layer', {change: [3, 5, '']}],
    ['down reaches the tail before the point', {key: 'ArrowDown'}],
    ['down reaches the point', {key: 'ArrowDown'}],
    ['page up reaches the tail', {key: 'PageUp'}],
]);

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
