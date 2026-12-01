// Capture with capture_browser_fixture.mjs and the pinned Lezer grammar packages.
import {insertNewlineAndIndent} from '@codemirror/commands';
import {forceParsing, syntaxTree, syntaxTreeAvailable} from '@codemirror/language';
import {lezerLanguage} from '@codemirror/lang-lezer';
import {EditorView} from '@codemirror/view';
import {NodeProp} from '@lezer/common';

// Fix the parser clock so bootstrap and forceParsing have reproducible budgets.
Date.now = () => 4_000_000;
const prefixCount = 500;
const prefix = 'Padding { "x" }\n'.repeat(prefixCount);
const tail = '// 😀\n@top Main {  }';
const source = prefix + tail;
const bytes = new TextEncoder();
const rows = [];

function descendants(tree) {
    const children = new Set();
    const pending = [...tree.children];
    while (pending.length) {
        const child = pending.pop();
        children.add(child);
        if (child.children) pending.push(...child.children);
    }
    return children;
}

for (const closedBy of [true, false]) {
    const language = closedBy ? lezerLanguage : lezerLanguage.configure({
        props: [NodeProp.closedBy.add({'{': []})],
    });
    const editAt = source.lastIndexOf('}') - 1;
    const view = new EditorView({doc: source, extensions: [language], parent: document.body});
    const complete = () => {
        const end = view.state.doc.length;
        if (!forceParsing(view, end, 20) || !syntaxTreeAvailable(view.state, end)) {
            throw new Error('expected a completed viewport tree');
        }
    };
    try {
        complete();
        const old = view.state;
        const before = syntaxTree(old);
        const oldNodes = descendants(before);
        view.dispatch({changes: {from: editAt, insert: ' '}, selection: {anchor: editAt + 1}});
        complete();
        const edited = syntaxTree(view.state);
        const reused = [...descendants(edited)].some(child => oldNodes.has(child));
        if (!insertNewlineAndIndent(view)) throw new Error('Enter was not handled');
        rows.push(JSON.stringify({
            closedBy, tail, prefixCount, editAt: bytes.encode(source.slice(0, editAt)).length,
            reused, retained: syntaxTree(old) === before && old.doc.toString() === source,
            after: view.state.sliceDoc(prefix.length),
            head: bytes.encode(view.state.sliceDoc(0, view.state.selection.main.head)).length,
        }));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
