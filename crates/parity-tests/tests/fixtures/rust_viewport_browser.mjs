// Capture with capture_browser_fixture.mjs, Chromium, and @codemirror/lang-rust.
import {Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {Language, ensureSyntaxTree, forceParsing, syntaxTree, syntaxTreeAvailable} from '@codemirror/language';
import {rustLanguage} from '@codemirror/lang-rust';
import {NodeProp} from '@lezer/common';

const jobs = new Map();
let next = 0;
globalThis.requestIdleCallback = callback => { jobs.set(++next, callback); return next; };
globalThis.cancelIdleCallback = id => jobs.delete(id);
Date.now = () => 4_000_000;
const marker = new NodeProp();
const config = name => rustLanguage.configure({props: [marker.add({RawString: name})]}, name);
const slot = new Compartment();
let source = 'fn α() { let s = r##"😀外"##;\r\n    use_text(s);\r}\r\n'.repeat(420);
const view = new EditorView({doc: source, parent: document.body, extensions: [slot.of(config('first')),
    rustLanguage.data.of({probe: 'rust'}), EditorView.theme({'&': {height: '140px'}, '.cm-scroller': {overflow: 'auto'}})]});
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
    let quoted = null;
    tree.iterate({enter(node) {
        if (!quoted && node.name === 'RawString') quoted = [byteAt(raw, node.from), byteAt(raw, node.to), node.type.prop(marker)];
    }});
    return {root: byteAt(raw, tree.length), quoted};
}
function emit(step, extra = {}) {
    const state = view.state;
    rows.push({step, length: byteAt(source, state.doc.length), viewport: byteAt(source, view.viewport.to),
        coverage: byteAt(source, state.field(Language.state, false)?.context.treeLen ?? 0), complete: syntaxTreeAvailable(state),
        data: state.languageDataAt('probe', 1), ...describe(syntaxTree(state), source), ...extra});
}
try {
    const original = view.state, raw = source;
    emit('install');
    let target = 0;
    for (let i = 0; i < 140; ++i) target = original.doc.toString().indexOf('use_text(s)', target) + 'use'.length;
    const stage = ensureSyntaxTree(original, target, 10);
    emit('stage', {request: byteAt(source, target), stage: stage && describe(stage, source)});
    const forced = forceParsing(view, target, 10);
    emit('publish', {forced, sameTree: syntaxTree(view.state) === stage});
    const at = original.doc.toString().indexOf('😀');
    view.dispatch({changes: {from: at, to: at + 2, insert: '•'}});
    source = source.replace('😀', '•');
    emit('edit', {retained: describe(syntaxTree(original), raw)});
    await new Promise(resolve => setTimeout(resolve, 120));
    const pending = [...jobs.values()];
    jobs.clear();
    for (const job of pending) job({timeRemaining: () => 100});
    emit('idle');
    view.dispatch({effects: slot.reconfigure(config('next'))});
    emit('swap');
    view.dispatch({effects: slot.reconfigure([])});
    emit('detach');
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
