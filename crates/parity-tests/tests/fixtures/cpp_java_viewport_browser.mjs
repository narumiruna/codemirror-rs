// Capture with capture_browser_fixture.mjs and @codemirror/lang-cpp,@codemirror/lang-java.
import {cppLanguage} from '@codemirror/lang-cpp';
import {javaLanguage} from '@codemirror/lang-java';
import {defineLanguageFacet, ensureSyntaxTree, forceParsing, Language, languageDataProp, syntaxTree} from '@codemirror/language';
import {Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {NodeProp} from '@lezer/common';

Date.now = () => 4_000_000;
globalThis.requestIdleCallback = () => 1;
globalThis.cancelIdleCallback = () => {};
const markers = new NodeProp();
const rows = [];
function offsetMap(text) {
    const byteAt = new Map([[0, 0]]);
    const encoder = new TextEncoder();
    let units = 0, bytes = 0;
    for (const part of text.match(/\r\n|[^]/gu)) {
        units += part === '\r\n' ? 1 : part.length;
        bytes += encoder.encode(part).length;
        byteAt.set(units, bytes);
    }
    return at => {
        if (!byteAt.has(at)) throw Error(`Position inside a scalar: ${at}`);
        return byteAt.get(at);
    };
}
const member = '  String label = "😀舟";\r\n  void run() { render(label); }\r\n';
for (const [mode, base, top, token, find, input] of [
    ['cpp', cppLanguage, 'Program', 'RawString', 'return a',
        'int f() { auto a = R"tag(😀舟)tag";\r    return a[0]; }\r\n'.repeat(380)],
    ['program', javaLanguage, 'Program', 'StringLiteral', 'render(label)',
        ('class Demo {\r\n' + member + '}\r\n').repeat(350)],
    ['class', javaLanguage, 'ClassContent', 'StringLiteral', 'render(label)', member.repeat(390)],
]) {
    // Give both Java root rows distinct metadata. Only the selected root applies.
    const program = defineLanguageFacet({probe: 'program'});
    const clazz = defineLanguageFacet({probe: 'class'});
    const config = label => base.configure({top, props: [markers.add({[token]: label}),
        languageDataProp.add(row => row.name === 'ClassContent' ? clazz : row.isTop ? program : undefined),
    ]}, label);
    let source = input;
    const slot = new Compartment();
    const view = new EditorView({doc: source, parent: document.body, extensions: [slot.of(config('current')),
        EditorView.theme({'&': {height: '140px'}, '.cm-scroller': {overflow: 'auto'}})]});
    function describe(tree, text) {
        const byteAt = offsetMap(text);
        let first = null, last = null, count = 0;
        tree.iterate({enter(node) {
            if (node.name !== token) return;
            last = [byteAt(node.from), byteAt(node.to), node.type.prop(markers)];
            if (!first) first = last;
            ++count;
        }});
        return {top: tree.type.name, root: byteAt(tree.length), first, last, count};
    }
    const read = (step, extra = {}) => {
        const byteAt = offsetMap(source);
        rows.push({mode, step, visible: byteAt(view.viewport.to), length: byteAt(view.state.doc.length),
            coverage: byteAt(view.state.field(Language.state).context.treeLen),
            data: view.state.languageDataAt('probe', 1),
            ...describe(syntaxTree(view.state), source), ...extra});
    };
    try {
        const retained = view.state;
        read('install');
        const normalized = view.state.doc.toString();
        let target = 0;
        for (let i = 0; i < 135; ++i) target = normalized.indexOf(find, target) + find.length - 1;
        const stage = ensureSyntaxTree(view.state, target, 20);
        read('stage', {target: offsetMap(source)(target), staged: describe(stage, source)});
        if (!forceParsing(view, target, 0)) throw Error(`Could not publish ${mode} stage`);
        read('published');
        const edit = normalized.indexOf('😀');
        view.dispatch({changes: {from: edit, to: edit + 2, insert: '〇'}});
        source = input.replace('😀', '〇');
        read('edit', {retained: describe(syntaxTree(retained), input)});
        if (!forceParsing(view, view.state.doc.length, 20)) throw Error(`Could not finish ${mode}`);
        read('full');
        view.dispatch({effects: slot.reconfigure(config('next'))});
        read('swap');
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
