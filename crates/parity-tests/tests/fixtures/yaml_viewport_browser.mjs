// Capture with capture_browser_fixture.mjs, Chromium, and @codemirror/lang-yaml.
import {EditorView} from '@codemirror/view';
import {Compartment} from '@codemirror/state';
import {Language, ensureSyntaxTree, forceParsing, syntaxTree, syntaxTreeAvailable} from '@codemirror/language';
import {yamlLanguage} from '@codemirror/lang-yaml';
import {NodeProp} from '@lezer/common';

const callbacks = new Map();
let next = 0;
globalThis.requestIdleCallback = callback => { callbacks.set(++next, callback); return next; };
globalThis.cancelIdleCallback = id => callbacks.delete(id);
Date.now = () => 4_000_000;
const marker = new NodeProp();
const config = name => yamlLanguage.configure({props: [marker.add({QuotedLiteral: name})]}, name);
const slot = new Compartment();
const parent = document.body.appendChild(document.createElement('div'));
let source = 'root:\r\n' + '  - value: "😀外"\r\n    count: 1\r\n'.repeat(520);
const view = new EditorView({doc: source, parent, extensions: [slot.of(config('first')), yamlLanguage.data.of({probe: 'yaml'}),
    EditorView.theme({'&': {height: '140px'}, '.cm-scroller': {overflow: 'auto'}})]});
const rows = [];
const byteAt = (raw, pos) => {
    let units = 0, bytes = 0;
    const encoder = new TextEncoder();
    for (const part of raw.match(/\r\n|[^]/gu)) {
        if (units >= pos) break;
        units += part === '\r\n' ? 1 : part.length;
        bytes += encoder.encode(part).length;
    }
    if (units !== pos) throw Error('position splits a scalar');
    return bytes;
};
function describe(tree, raw) {
    let quote = null;
    tree.iterate({enter(node) {
        if (!quote && node.name === 'QuotedLiteral') quote = [byteAt(raw, node.from), byteAt(raw, node.to), node.type.prop(marker)];
    }});
    return {root: byteAt(raw, tree.length), quote};
}
function record(step, extra = {}) {
    const state = view.state;
    rows.push(JSON.stringify({step, length: byteAt(source, state.doc.length), viewport: byteAt(source, view.viewport.to),
        coverage: byteAt(source, state.field(Language.state, false)?.context.treeLen ?? 0),
        complete: syntaxTreeAvailable(state), data: state.languageDataAt('probe', 1),
        ...describe(syntaxTree(state), source), ...extra}));
}
try {
    const original = view.state, raw = source;
    record('install');
    let target = 0;
    for (let i = 0; i < 140; ++i) target = original.doc.toString().indexOf('count: 1', target) + 'count:'.length;
    const staged = ensureSyntaxTree(original, target, 10);
    record('stage', {request: byteAt(source, target), available: syntaxTreeAvailable(original, target),
        stage: staged && describe(staged, source), sameState: original === view.state});
    const forced = forceParsing(view, target, 10);
    record('publish', {forced, sameTree: syntaxTree(view.state) === staged});
    const from = original.doc.toString().indexOf('😀');
    view.dispatch({changes: {from, to: from + 2, insert: '○'}});
    source = source.replace('😀', '○');
    record('edit', {retained: describe(syntaxTree(original), raw)});
    await new Promise(resolve => setTimeout(resolve, 120));
    const scheduled = [...callbacks.values()];
    callbacks.clear();
    for (const callback of scheduled) callback({timeRemaining: () => 100});
    record('idle');
    view.dispatch({effects: slot.reconfigure(config('next'))});
    record('swap');
    view.dispatch({effects: slot.reconfigure([])});
    record('detach');
} finally {
    view.destroy();
    parent.remove();
}
globalThis.nativeSupport = rows;
