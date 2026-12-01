// Capture with pinned @codemirror/lang-lezer. Grammar source is only editor text.
import {forceParsing, syntaxTree} from '@codemirror/language';
import {lezerLanguage} from '@codemirror/lang-lezer';
import {EditorView} from '@codemirror/view';

const item = 'Padding { "猫" }\r\n', count = 1600;
const tail = '@top Main { "old" }\r\n';
const source = item.repeat(count) + tail;
const insert = '🧪';
const encoder = new TextEncoder();
const byte = (doc, at) => encoder.encode(doc.sliceString(0, at, '\r\n')).length;
function descendants(tree) {
    const results = new Set(), pending = [...tree.children];
    while (pending.length) {
        const node = pending.pop();
        results.add(node);
        if (node.children) pending.push(...node.children);
    }
    return results;
}
const originalNow = Date.now;
const records = [];
try {
    Date.now = () => 4_000_000;
    const view = new EditorView({doc: source, extensions: [lezerLanguage], parent: document.body});
    try {
        if (!forceParsing(view, view.state.doc.length, 100)) throw new Error('expected a completed old tree');
        const old = view.state, tree = syntaxTree(old), recordsBefore = descendants(tree);
        const from = old.doc.toString().lastIndexOf('old'), to = from + 3;
        view.dispatch({changes: {from, to, insert}});
        const next = view.state.doc;
        if (!forceParsing(view, next.length, 100)) throw new Error('expected a completed edited tree');
        const current = syntaxTree(view.state), leaf = current.resolveInner(from, 1);
        records.push(JSON.stringify({item, count, tail, edit: [byte(old.doc, from), byte(old.doc, to), insert],
            leaf: [leaf.name, byte(next, leaf.from), byte(next, leaf.to)],
            reused: [...descendants(current)].some(node => recordsBefore.has(node)),
            retained: syntaxTree(old) === tree && old.doc.sliceString(0, old.doc.length, '\r\n') === source}));
    } finally {
        view.destroy();
    }
} finally {
    Date.now = originalNow;
}
globalThis.nativeSupport = records;
