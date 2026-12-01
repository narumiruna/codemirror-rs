// Capture with @codemirror/lang-cpp,@codemirror/lang-java,@codemirror/lang-rust.
import {Language, ensureSyntaxTree, forceParsing, syntaxTree} from '@codemirror/language';
import {cppLanguage} from '@codemirror/lang-cpp';
import {javaLanguage} from '@codemirror/lang-java';
import {rustLanguage} from '@codemirror/lang-rust';
import {EditorView} from '@codemirror/view';

const cases = [
    ['cpp', cppLanguage, 'void f() {\r\n  work(u8"é💡");\r\n', '  work("old");\r\n}\r\n'],
    ['java', javaLanguage, 'class Main {\r\nvoid run() {\r\n  work("é💡");\r\n', '  work("old");\r\n}\r\n}\r\n'],
    ['java-members', javaLanguage.configure({top: 'ClassContent'}), 'void run() {\r\n  work("é💡");\r\n', '  work("old");\r\n}\r\n'],
    ['rust', rustLanguage, 'fn run() {\r\n  work(r#"é💡"#);\r\n', '  work(r#"old"#);\r\n}\r\n'],
];
const item = '  work(1, 2); // keep\r\n';
const count = 1800;
const requested = 28000;
const encoder = new TextEncoder();
const byteAt = (doc, at) => encoder.encode(doc.sliceString(0, at, '\r\n')).length;
const records = [];
const originalNow = Date.now, now = () => 4_000_000;
try {
    Date.now = now;
    for (const [grammar, language, prefix, tail] of cases) {
        const source = prefix + item.repeat(count) + tail;
        const strict = false;
        const view = new EditorView({doc: source, extensions: [language.configure({strict})], parent: document.body});
        try {
            const old = view.state, oldTree = syntaxTree(old);
            const context = () => view.state.field(Language.state).context;
            let calls = 0;
            Date.now = () => now() + (++calls > 8500 ? 11 : 0);
            const ready = ensureSyntaxTree(old, requested, 10);
            Date.now = now;
            const pending = context().parse?.parsedPos ?? -1;
            if (ready || pending <= 9000 || pending >= requested) throw new Error(`unexpected ${grammar} frontier: ${pending}`);
            const from = old.doc.toString().lastIndexOf('old'), insert = '猫😀';
            view.dispatch({changes: {from, to: from + 3, insert}});
            const next = view.state.doc, through = context().treeLen, published = syntaxTree(view.state).length;
            if (!forceParsing(view, next.length, 100)) throw new Error(`expected complete ${grammar} syntax`);
            const leaf = syntaxTree(view.state).resolveInner(from, 1);
            records.push(JSON.stringify({grammar, strict, prefix, item, count, tail, requested: byteAt(old.doc, requested),
                initial: byteAt(old.doc, oldTree.length), pending: byteAt(old.doc, pending),
                edit: [byteAt(old.doc, from), byteAt(old.doc, from + 3), insert], through: byteAt(next, through),
                published: byteAt(next, published), leaf: [leaf.name, byteAt(next, leaf.from), byteAt(next, leaf.to)],
                retained: syntaxTree(old) === oldTree && old.doc.sliceString(0, old.doc.length, '\r\n') === source}));
        } finally {
            view.destroy();
        }
    }
} finally {
    Date.now = originalNow;
}
globalThis.nativeSupport = records;
