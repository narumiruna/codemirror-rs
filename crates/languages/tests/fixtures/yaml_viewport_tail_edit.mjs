// Capture with pinned @codemirror/lang-yaml. Editor input is only YAML text.
import {Language, ensureSyntaxTree, forceParsing, syntaxTree} from '@codemirror/language';
import {yamlLanguage} from '@codemirror/lang-yaml';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const prefix = 'root:\r\n  - key: é💡\r\n    note: start\r\n';
const item = '  - key: [alpha, beta]\r\n    note: keep\r\n';
const count = 900;
const tail = 'tail: old\r\n';
const source = prefix + item.repeat(count) + tail;
// CodeMirror indexes CRLF as one document unit. Report original byte offsets.
const byteAt = (doc, at) => encoder.encode(doc.sliceString(0, at, '\r\n')).length;
const requested = 28000;
const records = [];
const originalNow = Date.now;
const fixedNow = () => 4_000_000;

for (const strict of [false, true]) {
    Date.now = fixedNow;
    try {
        const view = new EditorView({
            doc: source,
            extensions: [yamlLanguage.configure({strict})],
            parent: document.body,
        });
        try {
            const old = view.state;
            const initial = syntaxTree(old);
            const context = () => view.state.field(Language.state).context;
            let calls = 0;
            Date.now = () => fixedNow() + (++calls > 8500 ? 11 : 0);
            const ready = ensureSyntaxTree(old, requested, 10);
            Date.now = fixedNow;
            const pending = context().parse?.parsedPos ?? -1;
            if (ready || pending <= 9000 || pending >= requested) {
                throw new Error(`unexpected YAML frontier: ${pending}`);
            }
            const from = old.doc.toString().lastIndexOf('old');
            const insert = '猫😀';
            view.dispatch({changes: {from, to: from + 3, insert}});
            const next = view.state.doc;
            const through = context().treeLen;
            const published = syntaxTree(view.state).length;
            if (!forceParsing(view, next.length, 100)) throw new Error('expected a complete YAML tree');
            const leaf = syntaxTree(view.state).resolveInner(from, 1);
            records.push(JSON.stringify({
                strict, prefix, item, count, tail, requested: byteAt(old.doc, requested),
                initial: byteAt(old.doc, initial.length), pending: byteAt(old.doc, pending),
                edit: [byteAt(old.doc, from), byteAt(old.doc, from + 3), insert],
                through: byteAt(next, through), published: byteAt(next, published),
                leaf: [leaf.name, byteAt(next, leaf.from), byteAt(next, leaf.to)],
                retained: syntaxTree(old) === initial && old.doc.sliceString(0, old.doc.length, '\r\n') === source,
            }));
        } finally {
            view.destroy();
        }
    } finally {
        Date.now = originalNow;
    }
}
globalThis.nativeSupport = records;
