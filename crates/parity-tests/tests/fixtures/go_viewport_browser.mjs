// Capture with capture_browser_fixture.mjs and @codemirror/lang-go.
import {EditorView} from '@codemirror/view';
import {Language, ensureSyntaxTree, forceParsing, syntaxTree} from '@codemirror/language';
import {goLanguage} from '@codemirror/lang-go';

Date.now = () => 1;
globalThis.requestIdleCallback = () => 1;
globalThis.cancelIdleCallback = () => {};
let text = 'package main\r\n' + 'func 次() {\r\n    draw(`😀外`)\r    println(true)\r\n}\r\n'.repeat(360);
const view = new EditorView({doc: text, parent: document.body, extensions: [goLanguage, EditorView.theme({'&': {height: '130px'}})]});
const rows = [];
function bytes(pos, source = text) {
    let units = 0, bytes = 0;
    for (const part of source.match(/\r\n|[^]/gu)) {
        if (units === pos) break;
        units += part === '\r\n' ? 1 : part.length;
        bytes += new TextEncoder().encode(part).length;
    }
    if (units !== pos) throw Error(`Invalid UTF-16 endpoint ${pos}`);
    return bytes;
}
function describe(tree, source) {
    const byTerm = [];
    tree.iterate({enter(node) {
        if (['String', 'CallExpr', '⚠'].includes(node.name))
            byTerm.push([node.type.id, node.from, node.to]);
    }});
    const rows = values => values.map(([id, from, to]) => [id, bytes(from, source), bytes(to, source)]);
    return {root: bytes(tree.length, source), terms: rows(byTerm.slice(0, 5)), tail: rows(byTerm.slice(-5))};
}
function inspect(step, fields = {}) {
    rows.push({step, visible: bytes(view.viewport.to), coverage: bytes(view.state.field(Language.state).context.treeLen),
        ...describe(syntaxTree(view.state), text), ...fields});
}
try {
    inspect('install');
    const start = view.state, original = text;
    const doc = view.state.doc.toString();
    let target = 0;
    for (let i = 0; i < 120; i++) target = doc.indexOf(')\n    println', target) + 2;
    const stage = ensureSyntaxTree(view.state, target, 20);
    inspect('stage', {target: bytes(target), staged: describe(stage, text)});
    if (!forceParsing(view, target, 20)) throw Error('Publisher did not commit');
    inspect('published');
    const at = start.doc.toString().indexOf('😀');
    view.dispatch({changes: {from: at, to: at + 2, insert: '古'}});
    text = text.replace('😀', '古');
    inspect('edit', {retained: describe(syntaxTree(start), original)});
    if (!forceParsing(view, view.state.doc.length, 20)) throw Error('Full parse did not finish');
    inspect('full');
} finally {
    view.destroy();
}
const broken = 'package a\r\nfunc f() { x := }';
const projected = broken.replaceAll('\r\n', '\n');
for (const cutoff of [3, 9, 10, projected.length]) {
    const parse = goLanguage.parser.configure({strict: true}).startParse(projected);
    parse.stopAt(cutoff);
    const record = {step: 'strict', source: broken, cutoff: bytes(cutoff, broken)};
    try {
        let output;
        while (!(output = parse.advance())) {}
        record.root = bytes(output.length, broken);
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!match) throw error;
        record.error = bytes(Number(match[1]), broken);
    }
    rows.push(record);
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
