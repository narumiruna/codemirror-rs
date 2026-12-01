// State command and syntax isolation from published JSON trees; no DOM.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-json-selection-isolates.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorSelection, EditorState} = await load('@codemirror/state');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {bidiIsolates, syntaxTreeAvailable} = await load('@codemirror/language');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {Direction, EditorView} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    Date.now = () => 4_000_000;
    function selectionRow(name, source, selections, main, steps) {
        const offsets = projectedOffsets(source);
        const editor = source.replace(/\r\n?/g, '\n');
        const index = marker => editor.indexOf(marker);
        const ranges = selections.map(([a, b]) => EditorSelection.range(index(a), index(b)));
        const view = {
            state: EditorState.create({doc: source, selection: EditorSelection.create(ranges, main),
                extensions: [jsonLanguage, EditorState.allowMultipleSelections.of(true)]}),
            dispatch: tr => { view.state = tr.state; },
        };
        const snapshot = () => [view.state.selection.ranges.map(r => [offsets.byteAt(r.anchor), offsets.byteAt(r.head), r.undirectional]), view.state.selection.mainIndex];
        const complete = syntaxTreeAvailable(view.state);
        const start = snapshot(), updates = [];
        for (let i = 0; i < steps; i++) updates.push([selectParentSyntax(view), snapshot()]);
        console.log(JSON.stringify({name, source, complete, start, updates}));
    }
    const sample = '{\r\n  "💡key": ["אב", {"short": 1234}],\r  "two": false\n}';
    selectionRow('expand from inside a string', sample, [['key','key']], 0, 5);
    selectionRow('prefer a narrower left node at a boundary', sample, [[': [', ': [']], 0, 4);
    selectionRow('reverse range expands undirectionally', sample, [['34','1234']], 0, 4);
    selectionRow('expand each range and retain the main selection', sample, [['אב','אב'], ['alse','alse']], 1, 4);
    selectionRow('complete nested syntax in a published prefix', '[{"one":"אב"},\n' + '0,\n'.repeat(1500) + '1]', [['אב','אב']], 0, 3);

    function isolateRow(name, configured, always, direction, visibleFragments) {
        const source = '{\r\n "אב": "plain",\r "key": "عرب 💡",\n "ascii": "last"\n}';
        const offsets = projectedOffsets(source);
        const editor = source.replace(/\r\n?/g, '\n');
        const visible = visibleFragments.map(text => {
            const from = editor.indexOf(text);
            return {from, to: from + text.length};
        });
        const language = configured ? jsonLanguage.configure({props: [NodeProp.isolate.add({PropertyName: 'rtl', String: 'ltr'})]}) : jsonLanguage;
        const isolation = bidiIsolates({alwaysIsolate: always});
        const [plugin] = isolation;
        const state = EditorState.create({doc: source, extensions: [language, isolation]});
        let value;
        const view = {state, visibleRanges: visible, textDirection: direction, plugin: key => key === plugin ? value : null};
        value = plugin.create(view);
        const marks = state.facet(EditorView.bidiIsolatedRanges)[0](view);
        const ranges = [];
        for (let mark = marks.iter(); mark.value; mark.next()) {
            ranges.push([offsets.byteAt(mark.from), offsets.byteAt(mark.to), mark.value.spec.attributes.dir]);
        }
        console.log(JSON.stringify({name, source, configured, direction, always, visible: visible.map(r => [offsets.byteAt(r.from), offsets.byteAt(r.to)]), ranges}));
    }
    isolateRow('fragmented automatic isolation', false, false, Direction.LTR, ['אב','عرب','last']);
    isolateRow('unconditional mark touches an edge', false, true, Direction.LTR, [',\n']);
    isolateRow('configured direction in an RTL view', true, false, Direction.RTL, ['plain','key','💡']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
