// node markdown_unit_deferred_code.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-deferred-units-'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const span = ({from, to}) => [from, to];
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {LanguageDescription, LanguageSupport, forceParsing, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const marker = new NodeProp();
    const named = (language, name) => language.configure({props: [marker.add(type => type.isTop ? name : undefined)]});
    const resolves = [], calls = [0, 0, 0];
    const language = (name, index, support) => LanguageDescription.of({name, load() {
        calls[index]++;
        return new Promise(resolve => { resolves[index] = () => resolve(new LanguageSupport(support)); });
    }});
    const slow = language('slow', 0, named(jsonLanguage, 'loaded JSON'));
    const later = language('later', 1, named(javascriptLanguage, 'loaded JS'));
    const empty = language('empty', 2, named(cssLanguage, 'unused CSS'));
    const css = named(cssLanguage, 'ready CSS');
    const choice = new Map([['\ud800slow', slow], ['later', later], ['empty', empty], ['css', css]]);
    const attachment = markdown({codeLanguages: word => choice.get(word),
        defaultCodeLanguage: named(jsonLanguage, 'fallback JSON')});
    const active = [attachment.language, cssLanguage, javascriptLanguage, jsonLanguage];
    const roles = ['M', 'C', 'J', 'N'];
    const lines = ['Z', '', '> ```\ud800slow\uFEFFopts', '> {', '>   "clé😀": [1, 2]', '> }', '> ```', '',
        '```css', '.x { color: red }', '```', '', '```later', 'const thing = {x: 1};', '```', '',
        '```\ud800slow', 'null', '```', '', '```unknown', 'false', '```', '', '```empty', '```'];
    const view = {state: EditorState.create({doc: Text.of(lines), extensions: [attachment,
        active.map((language, i) => language.data.of({role: roles[i]}))]}),
    dispatch(spec) { this.state = this.state.update(spec).state; }};
    const publish = () => assert(forceParsing(view, view.state.doc.length, 1000));
    const snapshot = (name, state) => {
        const code = [], pending = [];
        syntaxTree(state).iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const child = node.tree?.prop(NodeProp.mounted);
            if (!child || !['FencedCode', 'CodeBlock'].includes(node.name)) return;
            const host = span(node);
            const ranges = child.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            if (child.tree.type.name) code.push({host, ranges, marker: child.tree.type.prop(marker)});
            else pending.push({host, ranges});
        }});
        const data = Array.from({length: state.doc.length + 1}, (_, pos) => [-1, 1].map(side =>
            state.languageDataAt('role', pos, side)[0] ?? '-').join('')).join('');
        return {name, code, pending, data, regions: active.map(lang => lang.findRegions(state).map(span))};
    };
    publish();
    const retained = view.state;
    const rows = [snapshot('initial', retained)];
    assert.deepEqual(calls, [1, 1, 1]);
    assert.equal(rows[0].pending.length, 3);
    assert(!syntaxTreeAvailable(retained));
    const prefix = '😀\n';
    view.dispatch({changes: {from: 0, insert: prefix}});
    publish();
    rows.push(snapshot('edited', view.state));
    resolves[0]();
    await slow.load();
    publish();
    rows.push(snapshot('first ready', view.state));
    assert.equal(rows.at(-1).pending.length, 1);
    resolves[2]();
    await empty.load();
    publish();
    rows.push(snapshot('bodyless ready', view.state));
    resolves[1]();
    await later.load();
    publish();
    rows.push(snapshot('all ready', view.state));
    rows.push(snapshot('retained', retained));
    assert.equal(rows.at(-2).pending.length, 0);
    assert.deepEqual(rows.at(-1).code, rows[0].code);
    assert.deepEqual(calls, [1, 1, 1]);
    console.log(JSON.stringify({lines: lines.map(units), prefix: units(prefix), calls, rows}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
