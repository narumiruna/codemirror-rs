// Capture with capture_browser_fixture.mjs and pinned @codemirror/lang-xml.
import {Language, ensureSyntaxTree, forceParsing, syntaxTree} from '@codemirror/language';
import {xmlLanguage} from '@codemirror/lang-xml';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder(), records = [];
const prefix = '<root>\n<é>💡</é>\n';
const item = '<p id="a">v</p>\n';
const count = 1800;
const tail = '<tail>old</tail>\n</root>';
const source = prefix + item.repeat(count) + tail;
const byteAt = at => encoder.encode(source.slice(0, at)).length;
const requested = 24000;
const now = () => 4_000_000;
Date.now = now;

for (const strict of [false, true]) {
    const view = new EditorView({doc: source, extensions: [xmlLanguage.configure({strict})], parent: document.body});
    try {
        const old = view.state, initial = syntaxTree(old);
        const context = () => view.state.field(Language.state).context;
        let calls = 0;
        Date.now = () => now() + (++calls > 8500 ? 11 : 0);
        const ready = ensureSyntaxTree(view.state, requested, 10);
        Date.now = now;
        const frontier = context().parse?.parsedPos ?? -1;
        if (ready || frontier <= 9000 || frontier >= requested) throw new Error(`unexpected XML progress: ${frontier}`);
        const retained = {initial: byteAt(initial.length), pending: byteAt(frontier)};
        const from = source.lastIndexOf('old'), insert = '猫😀';
        view.dispatch({changes: {from, to: from + 3, insert}});
        const next = view.state.doc.toString();
        const through = encoder.encode(next.slice(0, context().treeLen)).length;
        const published = encoder.encode(next.slice(0, syntaxTree(view.state).length)).length;
        if (!forceParsing(view, next.length, 100)) throw new Error('expected a complete XML tree');
        const stack = syntaxTree(view.state).topNode.lastChild?.lastChild?.name;
        records.push(JSON.stringify({strict, prefix, item, count, tail, requested: byteAt(requested),
            ...retained, edit: [byteAt(from), byteAt(from + 3), insert], through, published,
            rootTail: stack, retained: syntaxTree(old) === initial && old.doc.toString() === source}));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = records;
