// Replay stock parent selection against verified CodeMirror archives, without a browser.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'lr-viewport-parent-selection.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Transaction} = await load('@codemirror/state');
    const {forceParsing} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');

    for (const [name, pkg, source, markers] of [
        ['cpp', 'cpp', 'int a() { return call("😀"); }\r\nint b() {}', ['😀', 'b()']],
        ['go', 'go', 'package demo\r\nfunc run() { print("😀") }', ['demo', '😀']],
        ['java', 'java', 'class Café {\r\n  String a = "😀";\r\n  void run() { a.length(); }\r\n}', ['Café', '😀', 'length']],
        ['java-class', 'java', 'String a = "😀";\r\nvoid run() { call(a); }', ['😀', 'call']],
        ['json', 'json', '{\r\n  "emoji": ["😀", {"c": true}]\r\n}', ['😀', 'true']],
        ['lezer', 'lezer', '@top Program { Item+ }\r\nItem { "😀" }', ['Item+', '😀']],
        ['rust', 'rust', 'fn run() { out("😀"); }\r\nfn main() {}', ['😀', 'main']],
        ['xml', 'xml', '<root key="é">\r\n  <child>😀</child>\r\n</root>', ['é', '😀']],
        ['yaml', 'yaml', 'root: ["😀", cat]\r\nother:\r\n  items: [a, b]', ['😀', 'items']],
    ]) {
        const exports = await load(`@codemirror/lang-${pkg}`);
        const language = name === 'java-class' ? exports.javaLanguage.configure({top:'ClassContent'}) : exports[`${pkg}Language`];
        const {units, byteAt} = projectedOffsets(source);
        const normalized = source.replace(/\r\n/g, '\n');
        const base = EditorState.create({doc: source, extensions: [language, EditorState.allowMultipleSelections.of(true)]});
        const view = {state:base, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        const fixture = view.state;
        const locations = markers.map(marker => [normalized.indexOf(marker), marker.length]);
        assert(locations.every(([at]) => at >= 0));
        const snapshot = selection => ({main: selection.mainIndex, ranges: selection.ranges.map(r => [byteAt(r.anchor), byteAt(r.head), r.undirectional])});
        const cases = [
            EditorSelection.cursor(locations[0][0] + locations[0][1]),
            EditorSelection.range(locations[0][0] + locations[0][1], locations[0][0]),
            EditorSelection.cursor(units),
        ].map(range => EditorSelection.create([range]));
        cases.push(EditorSelection.create(locations.map(([at]) => EditorSelection.cursor(at)), locations.length - 1));
        const scenarios = cases.map(selection => {
            let state = fixture.update({selection}).state;
            const steps = [];
            for (let i = 0; i < 12; i++) {
                let event = null, reveal = false;
                const handled = selectParentSyntax({state, dispatch(tr) {
                    assert(!tr.docChanged);
                    event = tr.annotation(Transaction.userEvent);
                    reveal = tr.scrollIntoView;
                    state = tr.state;
                }});
                steps.push({handled, event, reveal, selection: snapshot(state.selection)});
                if (!handled) break;
            }
            assert(!steps.at(-1).handled);
            return {selection: snapshot(selection), steps};
        });
        console.log(JSON.stringify({name, source, scenarios}));
    }
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
