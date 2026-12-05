// Capture with capture_browser_fixture.mjs, package @codemirror/merge.
import {getChunks, getOriginalDoc, unifiedMergeView} from '@codemirror/merge';
import {EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

function texts(count, ending, atEnd, header, contentLF) {
    const rows = Array.from({length: count}, (_, i) => i === 1000 ? '' : `old ${i} 🍏`);
    if (contentLF) {
        rows[0] += '\ncontinued 🍎';
        rows[1000] = '\nhidden continuation 🍋';
    }
    const prefix = header ? ['header'] : [];
    const doc = lines => contentLF ? Text.of(lines) : lines.join(ending);
    return {
        a: doc([...prefix, ...rows, ...(atEnd ? [] : ['tail'])]),
        b: doc([...prefix, atEnd ? 'new' : 'tail']),
    };
}

function sample(lines) {
    // Inspect both sides of the gap and the empty row revealed on expansion.
    return [0, 998, 999, 1000, 1001, lines.length - 1000, lines.length - 1]
        .filter((index, n, all) => index < lines.length && all.indexOf(index) === n)
        .map(index => {
            const line = lines[index];
            return [index, line.textContent, line.querySelector('.cm-deletedText')?.textContent ?? null];
        });
}

const cases = [
    {name: 'exactly 2000 rows', count: 2000},
    {name: 'exactly 2001 rows', count: 2001},
    {name: 'first collapsed size', count: 2002},
    {name: 'CRLF and translated label', count: 2005, ending: '\r\n', translated: true},
    {name: 'unterminated EOF chunk without fine paint', count: 2010, atEnd: true, highlight: false},
    {name: 'upstream absolute offsets split later chunk rows', count: 2002, ending: '\r\n', header: true},
    {name: 'content LF adds rows but does not trigger a gap at 2001 lines', count: 2001, contentLF: true, highlight: false},
    {name: 'content LF moves the visual gap index and adds expanded rows', count: 2002, contentLF: true, highlight: false},
];

globalThis.nativeSupport = cases.map(({name, count, ending = '\n', atEnd = false, header = false,
    highlight = true, translated = false, contentLF = false}) => {
    const {a, b} = texts(count, ending, atEnd, header, contentLF);
    const view = new EditorView({doc: b, parent: document.body, extensions: [
        EditorState.phrases.of(translated ? {'$ more lines': 'show $ deleted rows'} : {}),
        unifiedMergeView({original: a, highlightChanges: highlight, syntaxHighlightDeletions: false}),
    ]});
    try {
        const blocks = view.contentDOM.querySelectorAll('.cm-deletedChunk');
        if (blocks.length !== 1) throw Error(`expected a single deletion widget, got ${blocks.length}`);
        const block = blocks[0], gap = block.querySelector('.cm-collapsedLines');
        const rows = () => [...block.querySelectorAll('.cm-deletedLine > del')];
        const initial = rows();
        const gapIndex = gap ? [...block.children].filter(node => node.classList.contains('cm-deletedLine') &&
            (node.compareDocumentPosition(gap) & Node.DOCUMENT_POSITION_FOLLOWING)).length : null;
        const info = gap ? {index: gapIndex, label: gap.textContent} : null;
        const state = view.state, original = getOriginalDoc(state), chunks = getChunks(state).chunks;
        // Count the extra CR byte in the ASCII header, if present.
        const at = view.posAtDOM(block) + (header && ending === '\r\n' ? 1 : 0);
        if (gap) gap.click();
        const expanded = rows();
        if (block.querySelector('.cm-collapsedLines') ||
            view.state !== state || getOriginalDoc(view.state) !== original || getChunks(view.state).chunks !== chunks) {
            throw Error('expanding should only change the deletion widget');
        }
        return JSON.stringify({name, count, ending, atEnd, header, highlight, translated, at, gap: info,
            ...(contentLF ? {contentLF} : {}), initial: {length: initial.length, sample: sample(initial)},
            expanded: {length: expanded.length, sample: sample(expanded)}});
    } finally {
        view.destroy();
    }
});
