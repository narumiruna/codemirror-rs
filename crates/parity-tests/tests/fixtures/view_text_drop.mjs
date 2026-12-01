// Capture with capture_browser_fixture.mjs, package @codemirror/view, on non-macOS Chromium.
import {EditorSelection, EditorState, Prec, Transaction} from '@codemirror/state';
import {Decoration, EditorView, WidgetType} from '@codemirror/view';

if (/Mac/u.test(navigator.platform)) throw Error('capture uses non-macOS drop modifiers');
const base = {doc: 'ab c😀d ef', ranges: [[7, 3], [9, 9]], start: true};
const cases = [
    ['move-forward', {...base}],
    ['move-backward', {...base, drops: [{at: 0}]}],
    ['move-inside', {...base, drops: [{at: 4}]}],
    ['move-start', {...base, drops: [{at: 3}]}],
    ['move-end', {...base, drops: [{at: 7}]}],
    ['control-copy', {...base, drops: [{control: true}]}],
    ['alt-still-moves', {...base, drops: [{alt: true}]}],
    ['mapped-source', {...base, edits: [[3, 3, 'x'], [8, 8, 'y'], [5, 5, '💡']], select: 0}],
    ['deleted-source', {...base, edits: [[3, 7, '']]}],
    ['drag-end', {...base, end: true}],
    ['consumed-source', {...base, drops: [{control: true}, {}]}],
    ['source-widget', {...base, widget: [0, 2]}],
    ['touching-widget', {...base, widget: [1, 3]}],
    ['overlapping-widget', {...base, widget: [2, 4]}],
    ['external-text', {doc: 'a😀b', ranges: [[0, 0], [4, 4]], drops: [{at: 1, text: '🙂\r\nz\rw'}]}],
    ['input-output-order', {...base, filters: 'wrap', separator: '|', doc: 'a|c😀d|ef', ranges: [[2, 7]]}],
    ['empty-direct', {doc: 'ab', filters: 'wrap', drops: [{text: ''}]}],
    ['filtered-empty', {...base, filters: 'empty', drops: [{}, {text: 'again'}]}],
    ['empty-local-source', {doc: 'ab', start: true, filters: 'wrap'}],
    ['read-only', {...base, readOnly: true, filters: 'wrap', drops: [{}, {text: ''}]}],
    ['force-move', {...base, policy: 'move', drops: [{control: true}]}],
    ['force-copy', {...base, policy: 'copy'}],
    ['files', {...base, policy: 'move', filters: 'wrap', separator: '|', drops: [{files: ['one', '\u0000\u0001', 'two\t', 'end']}]}],
    ['empty-files-filtered', {doc: 'ab', filters: 'wrap', separator: '|', drops: [{files: ['\u000e\u001f']}]}],
];

class DragWidget extends WidgetType {
    toDOM() {
        const node = document.createElement('span');
        node.draggable = true;
        node.textContent = '[widget]';
        return node;
    }
    ignoreEvent() { return false; }
}

function dispatchDrag(type, transfer, target, coords = {}, drop = {}) {
    const event = new DragEvent(type, {
        bubbles: true, cancelable: true, dataTransfer: transfer,
        clientX: coords.x, clientY: coords.y, ctrlKey: !!drop.control, altKey: !!drop.alt,
    });
    target.dispatchEvent(event);
    return event.defaultPrevented;
}

function hit(view, pos) {
    for (const side of [1, -1]) {
        const rect = view.coordsAtPos(pos, side);
        if (!rect) continue;
        for (const offset of [0, -.25, .25, -1, 1]) {
            const point = {x: rect.left + offset, y: (rect.top + rect.bottom) / 2};
            if (view.posAtCoords(point, false) === pos) return point;
        }
    }
    throw Error(`could not hit ${pos} in ${view.state.doc}`);
}

async function run(name, spec) {
    const calls = [], attempted = [];
    const extensions = [EditorState.allowMultipleSelections.of(true)];
    if (spec.separator) extensions.push(EditorState.lineSeparator.of(spec.separator));
    if (spec.readOnly) extensions.push(EditorState.readOnly.of(true));
    if (spec.filters) {
        const wrap = (facet, side, tag, fn) => facet.of((text, state) => {
            calls.push([side, tag, text, state.doc.toString()]);
            return fn(text);
        });
        extensions.push(
            wrap(EditorView.clipboardOutputFilter, 'out', 'second', text => `${text}>`),
            Prec.high(wrap(EditorView.clipboardOutputFilter, 'out', 'first', text => `<${text}`)),
            wrap(EditorView.clipboardInputFilter, 'in', 'second', text => spec.filters === 'empty' ? '' : `${text}]`),
            Prec.high(wrap(EditorView.clipboardInputFilter, 'in', 'first', text => `[${text}`)),
        );
    }
    if (spec.policy) {
        extensions.push(
            EditorView.dragMovesSelection.of(() => { calls.push(['unexpected policy']); return false; }),
            Prec.high(EditorView.dragMovesSelection.of(event => {
                calls.push(['policy', event.ctrlKey]);
                return spec.policy === 'move';
            })),
        );
    }
    if (spec.widget) {
        extensions.push(EditorView.decorations.of(Decoration.set([
            Decoration.replace({widget: new DragWidget()}).range(...spec.widget),
        ])));
    }
    const view = new EditorView({
        doc: spec.doc,
        selection: EditorSelection.create((spec.ranges ?? [[0, 0]]).map(([a, h]) => EditorSelection.range(a, h))),
        extensions, parent: document.body,
        dispatchTransactions(trs, target) {
            for (const tr of trs) if (tr.isUserEvent('input.drop') || tr.isUserEvent('move.drop')) {
                attempted.push({changes: tr.changes.toJSON(), selection: tr.selection.toJSON(),
                    event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView});
            }
            target.update(trs);
        },
    });
    try {
        const transfer = new DataTransfer();
        let exported = null;
        if (spec.start) {
            dispatchDrag('dragstart', transfer, spec.widget ? view.contentDOM.querySelector('[draggable="true"]') : view.contentDOM);
            exported = transfer.getData('text/plain');
        }
        for (const [from, to, insert] of spec.edits ?? []) view.dispatch({changes: {from, to, insert}});
        if (spec.select !== undefined) view.dispatch({selection: {anchor: spec.select}});
        if (spec.end) dispatchDrag('dragend', transfer, view.contentDOM);
        const drops = [];
        for (const drop of spec.drops ?? [{}]) {
            let data = transfer;
            if ('text' in drop || drop.files) {
                data = new DataTransfer();
                if (drop.files) for (const [i, text] of drop.files.entries()) data.items.add(new File([text], `file-${i}`));
                else data.setData('text/plain', drop.text);
            }
            const coords = hit(view, drop.at ?? view.state.doc.length);
            const reads = [];
            const readAsText = FileReader.prototype.readAsText;
            let prevented;
            try {
                if (drop.files) FileReader.prototype.readAsText = function (...args) {
                    reads.push(new Promise(resolve => this.addEventListener('loadend', resolve, {once: true})));
                    return readAsText.apply(this, args);
                };
                prevented = dispatchDrag('drop', data, view.contentDOM, coords, drop);
            } finally {
                FileReader.prototype.readAsText = readAsText;
            }
            if (drop.files && reads.length !== drop.files.length) throw Error('missing file reads');
            await Promise.all(reads);
            drops.push({prevented, transaction: attempted.shift() ?? null,
                doc: view.state.doc.toString(), selection: view.state.selection.toJSON()});
        }
        return {name, spec, exported, calls, drops};
    } finally {
        view.destroy();
    }
}

const output = [];
for (const [name, spec] of cases) output.push(JSON.stringify(await run(name, spec)));
globalThis.nativeSupport = output;
