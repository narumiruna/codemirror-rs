// Capture with capture_browser_fixture.mjs and SHA-512-pinned @codemirror/merge.
import {getOriginalDoc, unifiedMergeView} from '@codemirror/merge';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const cases = [
    {name: 'block edit then reject', a: 'head 😀\nold 🐈\nextra old\nkept tail', b: 'head 😀\nnew 🐕\nkept tail',
        steps: [{insert: 'added\n'}, {action: 'reject', index: 1}, {action: 'reject'}]},
    {name: 'several changed rows', a: 'same\nold 🐈\nold two\nsame tail', b: 'same\nnew 🐕\nnew two\nsame tail'},
    {name: 'inline then accept', a: 'same 😀 very long cat name\nsame tail', b: 'same 😀 very long dog name\nsame tail',
        inline: true, highlight: false, steps: [{action: 'accept'}]},
    {name: 'deletion between unchanged lines', a: 'same 😀\nremoved\nkept tail', b: 'same 😀\nkept tail', inline: true},
    {name: 'all text deleted', a: 'old 🍋\nmore old', b: ''},
    {name: 'pure insertion without buttons', a: 'same 😀\nkept tail', b: 'same 😀\ninserted\nkept tail', controls: false},
    {name: 'inline without buttons', a: 'same 😀 very long cat name', b: 'same 😀 very long dog name',
        controls: false, inline: true},
    {name: 'changed final empty line and CRLF', a: 'head 😀\r\nold', b: 'head 😀\r\nnew\r\n'},
    {name: 'gutter disabled through an edit', a: 'same 😀\nold\nlast', b: 'same 😀\nnew\nlast', gutter: false,
        steps: [{insert: 'first\n'}]},
    {name: 'no changes', a: 'same', b: 'same'},
];
const selectors = [
    ['.cm-deletedChunk', 'cm-deletedLineGutter', 'deleted-block'],
    ['.cm-line.cm-changedLine', 'cm-changedLineGutter', 'changed-line'],
    ['.cm-line.cm-inlineChangedLine', 'cm-inlineChangedLineGutter', 'inline-changed-line'],
];

function capture(config) {
    const {a, b, inline, highlight, controls, gutter, steps = []} = config;
    const view = new EditorView({doc: b, parent: document.body, extensions: unifiedMergeView({
        original: a, allowInlineDiffs: inline, highlightChanges: highlight, mergeControls: controls, gutter,
    })});
    try {
        const snapshot = () => {
            const editor = view.state.doc, original = getOriginalDoc(view.state);
            const sliceEditor = to => editor.sliceString(0, to, b.includes('\r\n') ? '\r\n' : '\n');
            const bytes = at => encoder.encode(sliceEditor(at)).length;
            const column = view.dom.querySelector('.cm-changeGutter');
            let markers = null;
            if (column) {
                const blocks = Array.from(view.contentDOM.querySelectorAll(selectors.map(([selector]) => selector).join(',')));
                const rows = Array.from(column.children);
                if (rows.length !== blocks.length) throw Error(`${config.name}: ${rows.length} gutter rows for ${blocks.length} content rows`);
                markers = rows.map((row, i) => {
                    const block = blocks[i];
                    const [, className, kind] = selectors.find(([selector]) => block.matches(selector));
                    if (!row.classList.contains(className)) throw Error(`${config.name}: incorrect gutter role ${row.className} for ${kind}`);
                    return [bytes(view.posAtDOM(block)), kind];
                });
            }
            return {editor: sliceEditor(editor.length), original: original.sliceString(0, original.length, a.includes('\r\n') ? '\r\n' : '\n'),
                viewport: [bytes(view.viewport.from), bytes(view.viewport.to)], markers};
        };
        const frames = [snapshot()];
        for (const step of steps) {
            if (step.insert) view.dispatch({changes: {from: 0, insert: step.insert}});
            else {
                const button = view.contentDOM.querySelectorAll(`.cm-deletedChunk button[name=${step.action}]`)[step.index ?? 0];
                if (!button) throw Error(`${config.name}: missing ${step.action} button`);
                const at = view.posAtDOM(button.closest('.cm-deletedChunk'));
                step.at = encoder.encode(view.state.doc.sliceString(0, at, b.includes('\r\n') ? '\r\n' : '\n')).length;
                const event = new MouseEvent('mousedown', {bubbles: true, cancelable: true});
                if (button.dispatchEvent(event)) throw Error(`${config.name}: button did not handle ${step.action}`);
            }
            frames.push(snapshot());
        }
        return JSON.stringify({...config, frames});
    } finally {
        view.destroy();
    }
}

globalThis.nativeSupport = cases.map(capture);
