// From the repository root, capture with:
// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archive-root> <chrome> @codemirror/merge crates/merge/tests/fixtures/merge_deleted_widget_lifecycle.mjs
import {getChunks, getOriginalDoc, originalDocChangeEffect, unifiedMergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const prefix = `marker dog\n${'safe '.repeat(260)}\nlocal dog\nsteady one\nsteady two\n`;
const count = 2005;
const deletion = Array.from({length: count}, (_, i) => `old ${i} 🍏`).join('\n') + '\n';
const tail = 'tail';

globalThis.nativeSupport = [['B', '\n'], ['A', '\r\n']].map(([side, ending]) => {
    const raw = text => text.replaceAll('\n', ending);
    const separator = EditorState.lineSeparator.of(ending);
    const original = EditorState.create({doc: raw(prefix + deletion + tail), extensions: separator}).doc;
    const view = new EditorView({doc: raw(prefix + tail), parent: document.body, extensions: [
        separator, unifiedMergeView({original, syntaxHighlightDeletions: false}),
    ]});
    try {
        const steps = [];
        let previous, previousDOM;
        const snapshot = action => {
            const {chunks} = getChunks(view.state), a = getOriginalDoc(view.state), b = view.state.doc;
            const index = chunks.findIndex(ch => a.sliceString(ch.fromA, ch.fromA + 5) === 'old 0');
            const chunk = chunks[index];
            if (!chunk) throw Error(`expected large deletion chunk at ${action}`);
            const widget = [...view.contentDOM.querySelectorAll('.cm-deletedChunk')]
                .find(node => view.posAtDOM(node) === chunk.fromB);
            if (!widget) throw Error(`deletion widget not rendered at ${action}`);
            const gap = widget.querySelector('.cm-collapsedLines');
            const bytes = (doc, at) => new TextEncoder().encode(doc.sliceString(0, at, ending)).length;
            steps.push({action, index, anchors: [bytes(a, chunk.fromA), bytes(b, chunk.fromB)],
                sameChanges: chunk.changes === previous?.changes, sameWidget: widget === previousDOM, gap: !!gap});
            previous = chunk;
            previousDOM = widget;
            return gap;
        };
        const edit = changes => {
            const doc = side === 'A' ? getOriginalDoc(view.state) : view.state.doc;
            if (side === 'B') view.dispatch({changes});
            else {
                const tx = EditorState.create({doc, extensions: separator}).changes(changes);
                view.dispatch({effects: originalDocChangeEffect(view.state, tx)});
            }
        };
        const gap = snapshot('initial');
        const state = view.state;
        gap.click();
        if (view.state !== state) throw Error('a gap click must not change editor state');
        snapshot('click');
        view.dispatch({selection: {anchor: 1}});
        snapshot('selection');
        const before = side === 'A' ? original : view.state.doc;
        const from = prefix.indexOf('dog');
        edit({from, to: from + 3, insert: 'lions 🦁'});
        snapshot('move');
        const edited = side === 'A' ? getOriginalDoc(view.state) : view.state.doc;
        edit({from: 0, to: edited.length, insert: before});
        snapshot('rebuild');
        if (steps.map(step => +step.gap).join('') !== '10001' ||
            steps.map(step => +step.sameChanges).join('') !== '01110' ||
            steps.some(step => step.sameChanges !== step.sameWidget)) {
            throw Error(`unexpected widget lifecycle: ${JSON.stringify(steps)}`);
        }
        return JSON.stringify({side, ending, prefix, count, tail, steps});
    } finally {
        view.destroy();
    }
});
