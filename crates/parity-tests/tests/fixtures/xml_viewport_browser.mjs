// Capture with capture_browser_fixture.mjs, Chrome, and @codemirror/lang-xml.
import {EditorView} from '@codemirror/view';
import {Compartment} from '@codemirror/state';
import {Language, ensureSyntaxTree, forceParsing, syntaxTree, syntaxTreeAvailable} from '@codemirror/language';
import {xmlLanguage} from '@codemirror/lang-xml';
import {NodeProp} from '@lezer/common';

const callbacks = new Map();
let next = 0;
globalThis.requestIdleCallback = callback => { callbacks.set(++next, callback); return next; };
globalThis.cancelIdleCallback = id => callbacks.delete(id);
Date.now = () => 4_000_000;
const marker = new NodeProp();
const config = name => xmlLanguage.configure({props: [marker.add({AttributeValue: name})]}, name);
const slot = new Compartment();
const parent = document.body.appendChild(document.createElement('div'));
let source = '<?xml version="1.0"?>\r\n<root>\r\n' + '  <child tag="אב😀">z</child>\r\n'.repeat(600) + '</root>';
const view = new EditorView({doc: source, parent, extensions: [slot.of(config('first')), xmlLanguage.data.of({probe: 'xml'}), EditorView.theme({
    '&': {height: '140px'}, '.cm-scroller': {overflow: 'auto'},
})]});
const rows = [];
const byteAt = (raw, pos) => new TextEncoder().encode(raw.match(/\r\n|[^]/gu).reduce((acc, part) => {
    if (acc.units < pos) {
        acc.text += part;
        acc.units += part === '\r\n' ? 1 : part.length;
    }
    return acc;
}, {units: 0, text: ''}).text).length;
function describe(tree, raw) {
    const first = tree.topNode.getChild('Element');
    const att = first?.getChild('Element')?.getChild('OpenTag')?.getChild('Attribute')?.getChild('AttributeValue');
    return {root: byteAt(raw, tree.length), anchor: att ? [byteAt(raw, att.from), byteAt(raw, att.to), att.type.prop(marker)] : null};
}
function record(step, details = {}) {
    const {state} = view;
    const through = state.field(Language.state, false)?.context.treeLen ?? 0;
    rows.push(JSON.stringify({step, length: byteAt(source, state.doc.length), viewport: byteAt(source, view.viewport.to),
        coverage: byteAt(source, through), complete: syntaxTreeAvailable(state),
        data: state.languageDataAt('probe', state.doc.length), ...describe(syntaxTree(state), source), ...details}));
}
try {
    const initial = view.state, original = syntaxTree(initial), originalSource = source;
    record('install');
    let target = 0;
    for (let i = 0; i < 120; ++i) target = initial.doc.toString().indexOf('</child>', target) + '</child>'.length;
    const staged = ensureSyntaxTree(initial, target, 10);
    record('stage', {request: byteAt(source, target), available: syntaxTreeAvailable(initial, target),
        stage: staged && describe(staged, source), sameState: initial === view.state});
    const forced = forceParsing(view, target, 10);
    record('publish', {forced, sameTree: syntaxTree(view.state) === staged});
    const from = initial.doc.toString().indexOf('😀');
    view.dispatch({changes: {from, to: from + 2, insert: '鳥'}});
    source = source.replace('😀', '鳥');
    record('edit', {retained: describe(syntaxTree(initial), originalSource), sameInitial: syntaxTree(initial) === original});
    await new Promise(resolve => setTimeout(resolve, 120));
    const ready = [...callbacks.values()];
    callbacks.clear();
    for (const callback of ready) callback({timeRemaining: () => 100});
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
