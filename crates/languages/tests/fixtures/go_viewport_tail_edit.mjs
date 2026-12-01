// Capture with the pinned @codemirror/lang-go. The editor only parses sample text.
import {Language, ensureSyntaxTree, forceParsing, syntaxTree} from '@codemirror/language';
import {goLanguage} from '@codemirror/lang-go';
import {EditorView} from '@codemirror/view';

const prefix = 'package p\r\nfunc f() {\r\n  work("é💡")\r\n';
const item = '  work(1, 2) // keep\r\n';
const count = 1800, tail = '  work("old")\r\n}\r\n';
const source = prefix + item.repeat(count) + tail;
const requested = 28000;
const encoder = new TextEncoder();
const byteAt = (doc, at) => encoder.encode(doc.sliceString(0, at, '\r\n')).length;
const records = [];
const originalNow = Date.now;
const fixedNow = () => 4_000_000;
try {
    Date.now = fixedNow;
    for (const strict of [false, true]) {
        const view = new EditorView({doc: source, extensions: [goLanguage.configure({strict})], parent: document.body});
        try {
            const old = view.state, initial = syntaxTree(old);
            const context = () => view.state.field(Language.state).context;
            let calls = 0;
            Date.now = () => fixedNow() + (++calls > 8500 ? 11 : 0);
            const ready = ensureSyntaxTree(old, requested, 10);
            Date.now = fixedNow;
            const pending = context().parse?.parsedPos ?? -1;
            if (ready || pending <= 9000 || pending >= requested) throw new Error(`unexpected Go frontier: ${pending}`);
            const from = old.doc.toString().lastIndexOf('old'), insert = '猫😀';
            view.dispatch({changes: {from, to: from + 3, insert}});
            const next = view.state.doc, through = context().treeLen, published = syntaxTree(view.state).length;
            if (!forceParsing(view, next.length, 100)) throw new Error('expected a complete Go tree');
            const leaf = syntaxTree(view.state).resolveInner(from, 1);
            records.push(JSON.stringify({strict, prefix, item, count, tail, requested: byteAt(old.doc, requested),
                initial: byteAt(old.doc, initial.length), pending: byteAt(old.doc, pending),
                edit: [byteAt(old.doc, from), byteAt(old.doc, from + 3), insert], through: byteAt(next, through),
                published: byteAt(next, published), leaf: [leaf.name, byteAt(next, leaf.from), byteAt(next, leaf.to)],
                retained: syntaxTree(old) === initial && old.doc.sliceString(0, old.doc.length, '\r\n') === source}));
        } finally {
            view.destroy();
        }
    }
} finally {
    Date.now = originalNow;
}
globalThis.nativeSupport = records;
