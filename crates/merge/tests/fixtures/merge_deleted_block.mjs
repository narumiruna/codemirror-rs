// Capture with capture_browser_fixture.mjs, package @codemirror/merge.
import {getChunks, getOriginalDoc, originalDocChangeEffect, unifiedMergeView} from '@codemirror/merge';
import {ChangeSet, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const doc = input => Array.isArray(input) ? Text.of(input) : input;

function offsets(input) {
    const bytes = new Map([[0, 0]]);
    const encoder = new TextEncoder();
    let unit = 0, byte = 0;
    const items = Array.isArray(input) ? [...input.join('\n')] : input.match(/\r\n|[\s\S]/gu) ?? [];
    for (const ch of items) {
        unit += ch === '\r\n' ? 1 : ch.length;
        byte += encoder.encode(ch).length;
        bytes.set(unit, byte);
    }
    return pos => {
        if (!bytes.has(pos)) throw Error(`Invalid UTF-16 offset ${pos}`);
        return bytes.get(pos);
    };
}

function capture(view, a, b) {
    const aByte = offsets(a), bByte = offsets(b);
    const {chunks} = getChunks(view.state);
    const blocks = [...view.contentDOM.querySelectorAll('.cm-deletedChunk')];
    if (chunks.length !== blocks.length) throw Error('expected one deleted widget per chunk');
    return blocks.map((block, i) => {
        const chunk = chunks[i];
        let start = chunk.fromA;
        const lines = [...block.querySelectorAll('.cm-deletedLine > del')].map(del => {
            let current = start;
            const changed = [];
            for (const node of del.childNodes) {
                const end = current + node.textContent.length;
                if (node.classList?.contains('cm-deletedText')) changed.push([aByte(current), aByte(end)]);
                current = end;
            }
            const range = [aByte(start), aByte(current)];
            start = current + 1;
            return {range, text: del.textContent, changed};
        });
        const at = view.posAtDOM(block);
        if (at !== chunk.fromB) throw Error('unexpected widget anchor');
        return {at: bByte(at), lines};
    });
}

const cases = [
    {name: 'intraline emoji replacement', a: 'intro\r\nlet fruit = 🍏 + one;', b: 'intro\r\nlet fruit = 🍋 + one;'},
    {name: 'same replacement without fine marks', a: 'intro\r\nlet fruit = 🍏 + one;', b: 'intro\r\nlet fruit = 🍋 + one;', highlight: false},
    {name: 'two marks on one line', a: 'keep before X bridge Y after', b: 'keep before A bridge B after'},
    {name: 'whole-line insertion', a: 'before\nkeep', b: 'before\nnew\nkeep'},
    {name: 'whole-line deletion', a: 'before\nold 🍏\nkeep', b: 'before\nkeep'},
    {name: 'multiline deletion with an empty row', a: 'before\r\nold 🍏\r\n\r\nold end\r\nkeep', b: 'before\r\nnew 🍋\r\nkeep'},
    {name: 'changed final empty line', a: 'before\nold 🍏\n', b: 'before\nnew 🍋'},
    {name: 'unchanged final empty line', a: 'before\nold 🍏\n', b: 'before\nnew 🍋\n'},
    {name: 'empty original line', a: '', b: 'new 🍋'},
    {name: 'inline option retains the anchor but hides block text', a: 'long enough original X', b: 'long enough original Y', inline: true},
    {name: 'inline option falls back to a block', a: 'before\nold 🍏\nold end\nkeep', b: 'before\nnew 🍋\nkeep', inline: true},
    {name: 'two chunks after an edit to each document', a: 'old one\nkeep first\nkeep second\nkeep third\nold two',
        b: 'new one\nkeep first\nkeep second\nkeep third\nnew two', prefix: 'shared 😀\n'},
    {name: 'identical text', a: 'same 🐈', b: 'same 🐈'},
    {name: 'content LF splits fallback block rows, including a blank row',
        a: ['top', 'a 🍏 old\n\nwords\rstill', 'tail'], b: ['top', 'a 🍏 new and other', 'tail'], inline: true},
    {name: 'content CR stays in the row before content LF',
        a: ['top', 'keep 🐈 !\r\n<tail>X', 'tail'], b: ['top', 'keep 🐈 !?\n<tail>Y', 'tail']},
    {name: 'leading and trailing content LF have blank rows without fine marks',
        a: ['before', '\nold 🍏\n', 'after'], b: ['before', 'replacement 🍋', 'after'], highlight: false},
    {name: 'content CR stays before a recorded LF',
        a: ['top', 'old 🍏\r', 'next old', 'tail'], b: ['top', 'new 🍋', 'next new', 'tail']},
];

globalThis.nativeSupport = cases.map(({name, a, b, highlight = true, inline = false, prefix = ''}) => {
    const view = new EditorView({doc: doc(b), parent: document.body, extensions: unifiedMergeView({
        original: doc(a), highlightChanges: highlight, allowInlineDiffs: inline, syntaxHighlightDeletions: false,
    })});
    try {
        const original = a, editor = b;
        if (prefix) {
            const insert = Text.of(prefix.split('\n'));
            const changes = ChangeSet.of({from: 0, insert}, getOriginalDoc(view.state).length);
            const effect = originalDocChangeEffect(view.state, changes);
            view.dispatch({changes: {from: 0, insert}, effects: effect});
            a = prefix + a;
            b = prefix + b;
        }
        return JSON.stringify({name, a: original, b: editor, highlight, inline, prefix, blocks: capture(view, a, b)});
    } finally {
        view.destroy();
    }
});
