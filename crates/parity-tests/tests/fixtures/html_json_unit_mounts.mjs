// Run as an ES module against offline pinned packages (Node and browser).
import {EditorState, Compartment} from '@codemirror/state';
import {defineLanguageFacet, foldable, languageDataProp, matchBrackets, syntaxTree} from '@codemirror/language';
import {html, htmlLanguage} from '@codemirror/lang-html';
import {javascriptLanguage} from '@codemirror/lang-javascript';
import {jsonLanguage} from '@codemirror/lang-json';
import {IterMode, NodeProp} from '@lezer/common';

const marker = new NodeProp();
const alt = defineLanguageFacet({probe: 'alt-default'});
const props = label => marker.add({JsonText: label});
const first = jsonLanguage.parser.configure({strict: true, props: [props('first')]});
const second = jsonLanguage.parser.configure({props: [props('second')]});
const alternate = first.configure({props: [props('alternate'), languageDataProp.add({JsonText: alt})]});
const typed = a => a.type === 'application/json' && a['data-mode'] === 'typed';
const support = parser => html({nestedLanguages: [
    {tag: 'script', attrs: a => typed(a) && a.flag === '' && a['data-key'] === '&amp;\uD800', parser},
    {tag: 'script', attrs: typed, parser: second},
]});
const configurations = {stock: html(), first: support(first), alternate: support(alternate)};
const slot = new Compartment();
const open = (doc, config) => EditorState.create({doc, extensions: [
    slot.of(configurations[config]), EditorState.lineSeparator.of('\r\n'),
    htmlLanguage.data.of({probe: 'html'}), javascriptLanguage.data.of({probe: 'js'}),
    jsonLanguage.data.of({probe: 'json'}), alt.of({probe: 'alt'}),
]});
const source = '漢😀\r\n<SCRIPT type=text/plain type="application/json" data-mode=typed flag data-key="&amp;\uD800">' +
    '\r\n{\r\n  "clé😀":"值😀"\r\n}</script>\r\n' +
    '<script type=application/json data-mode=stock>[true]</script>\r\n' +
    '<script TYPE=application/json data-mode=typed>[false]</script>\r\n' +
    '<script type=unknown data-mode=typed>ignore</script>\r\n' +
    '<script type=application/json data-mode=typed></script>';
const units = text => text.split('').map(c => c.charCodeAt(0));
const span = ({from, to}) => [from, to];
const rows = [];
const observe = state => {
    const points = new Set([0, state.doc.length, state.doc.toString().indexOf('clé😀') + 4]);
    const mounts = [], brackets = [];
    syntaxTree(state).iterate({mode: IterMode.IgnoreMounts, enter(node) {
        if (node.name !== 'ScriptText') return;
        const child = node.tree?.prop(NodeProp.mounted)?.tree;
        if (!child) return;
        const syntax = [];
        if (child.type.name === 'JsonText') {
            child.iterate({enter: n => { syntax.push([n.type.id, n.name, ...span(n)]); }});
        }
        mounts.push([span(node), child.type.name, child.length, child.type.prop(marker) ?? null, syntax]);
        for (const at of [node.from - 1, node.from, node.from + 1, node.to - 1, node.to, node.to + 1]) {
            points.add(at);
        }
        const bracket = state.doc.sliceString(node.from, node.to).search(/[\[{]/);
        if (bracket !== -1) {
            const at = node.from + bracket;
            const hit = matchBrackets(state, at, 1);
            brackets.push([at, hit ? [span(hit.start), hit.end ? span(hit.end) : null, hit.matched] : null]);
        }
    }});
    const folds = Array.from({length: state.doc.lines}, (_, i) => {
        const line = state.doc.line(i + 1);
        return [span(line), foldable(state, line.from, line.to) ?? null];
    }).map(([line, fold]) => [line, fold && span(fold)]);
    const data = [...points].sort((a, b) => a - b).map(at => [at, ...[-1, 1].map(side => [
        state.languageDataAt('probe', at, side), jsonLanguage.isActiveAt(state, at, side),
    ])]);
    return {lines: Array.from({length: state.doc.lines}, (_, i) => units(state.doc.line(i + 1).text)),
        mounts, data, brackets, folds, json: jsonLanguage.findRegions(state).map(span),
        js: javascriptLanguage.findRegions(state).map(span)};
};
const emit = (transition, state) => rows.push(JSON.stringify({transition, ...observe(state)}));
const reconfigure = (state, config) => state.update({effects: slot.reconfigure(configurations[config])}).state;
const edit = (state, search, before, insert) => {
    const from = state.doc.toString().indexOf(search) + 'data-mode='.length;
    const to = from + before.length;
    if (state.doc.sliceString(from, to) !== before) throw new Error('bad edit');
    const next = state.update({changes: {from, to, insert}}).state;
    emit({edit: [from, to, units(insert)]}, next);
    return next;
};
const initial = open(source, 'stock');
emit({config: 'stock'}, initial);
const retained = reconfigure(initial, 'first');
emit({config: 'first'}, retained);
let state = edit(retained, 'data-mode=stock', 'stock', 'typed');
state = reconfigure(state, 'alternate');
emit({config: 'alternate'}, state);
state = edit(state, 'data-mode=typed flag', 'typed', 'fallback');
if (JSON.stringify(observe(state)) !== JSON.stringify(observe(open(state.sliceDoc(), 'alternate')))) {
    throw new Error('updated and fresh syntax disagree');
}
emit({retained: true}, retained);
globalThis.nativeSupport = rows;
