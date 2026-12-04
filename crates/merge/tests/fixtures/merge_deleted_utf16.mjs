// Capture with capture_browser_fixture.mjs, package @codemirror/merge 6.13.0.
import {getChunks, getOriginalDoc, originalDocChangeEffect, unifiedMergeView} from '@codemirror/merge';
import {ChangeSet, EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const stored = lines => Text.of(lines);
const phrase = 'open $ old rows \ud800';
const del = node => node.classList.contains('cm-deletedLine');
const chunks = view => getChunks(view.state).chunks;
const widgets = view => [...view.contentDOM.querySelectorAll('.cm-deletedChunk')];
const control = widget => widget.querySelector('.cm-collapsedLines');

function viewFor(a, b, highlightChanges = true, translated = false) {
    return new EditorView({doc: b, parent: document.body, extensions: [
        EditorState.lineSeparator.of('\r\n'),
        EditorState.phrases.of(translated ? {'$ more lines': phrase} : {}),
        unifiedMergeView({original: a, highlightChanges, syntaxHighlightDeletions: false, mergeControls: false}),
    ]});
}

function rows(nodes, start, end, a) {
    return nodes.map(node => {
        const row = node.firstChild;
        let at = start;
        const changed = [];
        for (const child of row.childNodes) {
            const next = at + child.textContent.length;
            if (child.classList?.contains('cm-deletedText') && next > at) changed.push([at, next]);
            at = next;
        }
        if (row.textContent !== a.sliceString(start, at) || at > end) throw Error('invalid row position');
        const result = [start, at, units(row.textContent), changed];
        start = Math.min(at + 1, end);
        return result;
    });
}

function bounds(chunk, a) {
    const first = a.lineAt(chunk.fromA).number, last = a.lineAt(chunk.endA).number;
    return last - first <= 2000 ? null : [a.line(first + 999).to, a.line(last - 999).from];
}

function summarize(rows) {
    const digest = [...JSON.stringify(rows)].reduce((hash, c) => Math.imul(hash ^ c.charCodeAt(0), 16777619), 2166136261);
    return {length: rows.length, digest: digest >>> 0};
}

function inspect(view, widget, chunk, offsets, expanding = false) {
    const state = view.state, a = getOriginalDoc(state), children = [...widget.children];
    const at = view.posAtDOM(widget);
    if (at !== chunk.fromB) throw Error('unexpected widget anchor');
    if (!offsets) return {at, lines: rows(children.filter(del), chunk.fromA, chunk.endA, a)};
    const [left, right] = offsets.map(pos => Math.min(chunk.fromA + pos, chunk.endA));
    if (expanding) {
        const index = children.findIndex(child => !del(child));
        if (index < 0 || control(widget)) throw Error('missing expanded rows');
        const middle = Math.min(chunk.fromA + offsets[0] + 1, chunk.endA);
        return {at, lines: summarize([
            ...rows(children.slice(0, index), chunk.fromA, left, a),
            ...rows([...children[index].children], middle, chunk.endA, a),
            ...rows(children.slice(index + 1), right, chunk.endA, a),
        ])};
    }
    const gap = control(widget), index = children.indexOf(gap);
    if (index < 0) throw Error('missing gap');
    const reveal = Math.min(chunk.fromA + offsets[0] + 1, chunk.endA);
    return {at, gap: {index, range: [reveal, Math.max(reveal, Math.min(chunk.fromA + offsets[1] - 1, chunk.endA))],
        label: units(gap.textContent)}, lines: summarize([
        ...rows(children.slice(0, index), chunk.fromA, left, a),
        ...rows(children.slice(index + 1), right, chunk.endA, a),
    ])};
}

const small = [
    ['literal CRLF, blank rows and unpaired surrogates', ['top', '\nold\ud800\r\n\nlast\udc00\n', 'end'], ['top', 'new 🍋', 'end']],
    ['same without change marks', ['top', '\nold\ud800\r\n\nlast\udc00\n', 'end'], ['top', 'new 🍋', 'end'], false],
    ['literal CRLF adjacent to stored LF', ['top', 'keep 🐈 !\r\n<tail>X\r', 'end'], ['top', 'keep 🐈 !?\n<tail>Y', 'end']],
    ['changed final blank line', ['before', 'old 🍏', ''], ['before', 'new 🍋']],
    ['unchanged final blank line', ['before', 'old 🍏', ''], ['before', 'new 🍋', '']],
    ['empty original final row', [''], ['new 🍋']],
    ['whole-line insertion', ['before', 'after'], ['before', 'new', 'after']],
    ['whole-line deletion ending on a break', ['before', 'old', 'after'], ['before', 'after']],
    ['relative minus one at a shared break', ['🚲 a', 'b', '🚲 a'], ['🚲 a', 'a', '🚲 a', 'b', 'é', 'é', '🚲 a']],
    ['span starts inside a surrogate pair', ['title', '\ud83d\ude00'], ['title', '\ud83d']],
    ['span ends inside a surrogate pair', ['title', '\ud83d\ude00'], ['title', '\ude00']],
    ['two separated changes in one row', ['keep before X bridge Y after'], ['keep before A bridge B after']],
    ['identical text', ['same'], ['same']],
].map(([name, a, b, highlight = true]) => {
    const view = viewFor(stored(a), stored(b), highlight);
    try {
        const blocks = widgets(view);
        if (blocks.length !== chunks(view).length) throw Error('missing widget');
        return {name, a: a.map(units), b: b.map(units), highlight,
            blocks: blocks.map((widget, i) => inspect(view, widget, chunks(view)[i], null))};
    } finally {
        view.destroy();
    }
});

const large = [
    {count: 2001, literals: true},
    {count: 2002, literals: true, translated: true},
    {count: 2005, header: 6},
    {count: 2002, header: 16000},
    {count: 2002, header: 11, highlight: false},
].map(({count, header = 0, literals = false, highlight = true, translated = false}) => {
    const prefix = header ? ['h'.repeat(header)] : [];
    const deleted = Array.from({length: count}, (_, n) => n === 1000 ? '' : `old ${n} 🍏`);
    if (literals) {
        deleted[0] += '\r\ncontinued \ud800';
        deleted[1000] = '\n\rhidden \udc00';
    }
    const a = stored([...prefix, ...deleted, 'tail']), b = stored([...prefix, 'tail']);
    const view = viewFor(a, b, highlight, translated);
    try {
        const [widget] = widgets(view), [chunk] = chunks(view), state = view.state;
        const offsets = bounds(chunk, a);
        const fold = inspect(view, widget, chunk, offsets);
        if (!offsets) fold.lines = summarize(fold.lines);
        control(widget)?.click();
        if (view.state !== state || getOriginalDoc(state) !== a || chunks(view)[0] !== chunk) throw Error('click edited state');
        return {count, header, literals, highlight, translated, fold,
            expanded: offsets ? inspect(view, widget, chunk, offsets, true) : fold};
    } finally {
        view.destroy();
    }
});

const lifecycle = ['A', 'B'].map(side => {
    const prefix = ['marker dog 🐈', 'safe '.repeat(260), 'local dog', 'steady one', 'steady two'];
    const deleted = Array.from({length: 2005}, (_, i) => `old ${i} 🍏`);
    const a = stored([...prefix, ...deleted, 'tail']), b = stored([...prefix, 'tail']);
    const view = viewFor(a, b);
    try {
        const steps = [];
        let previous, previousDOM, offsets;
        const snapshot = action => {
            const a = getOriginalDoc(view.state);
            const index = chunks(view).findIndex(chunk => a.sliceString(chunk.fromA, chunk.fromA + 5) === 'old 0');
            const chunk = chunks(view)[index];
            if (!chunk) throw Error('large chunk missing');
            const widget = widgets(view).find(node => view.posAtDOM(node) === chunk.fromB);
            if (!widget) throw Error('large widget missing');
            const same = chunk.changes === previous?.changes;
            if (same !== (widget === previousDOM)) throw Error('widget reuse mismatch');
            if (!same) offsets = bounds(chunk, a);
            const gap = control(widget);
            steps.push({action, index, from: chunk.fromA, same,
                widget: inspect(view, widget, chunk, offsets, !gap)});
            previous = chunk;
            previousDOM = widget;
            return gap;
        };
        const edit = spec => {
            if (side === 'B') view.dispatch({changes: spec});
            else {
                const changes = ChangeSet.of(spec, getOriginalDoc(view.state).length);
                view.dispatch({effects: originalDocChangeEffect(view.state, changes)});
            }
        };
        const gap = snapshot('initial'), state = view.state;
        gap.click();
        if (view.state !== state) throw Error('gap click edited state');
        snapshot('click');
        view.dispatch({selection: {anchor: 1}});
        snapshot('selection');
        edit({from: 7, to: 10, insert: 'lions 🦁'});
        snapshot('move');
        const edited = side === 'A' ? getOriginalDoc(view.state) : view.state.doc;
        edit({from: 0, to: edited.length, insert: side === 'A' ? a : b});
        snapshot('rebuild');
        return {side, steps};
    } finally {
        view.destroy();
    }
});

globalThis.nativeSupport = [...small, ...large, ...lifecycle].map(row => JSON.stringify(row));
