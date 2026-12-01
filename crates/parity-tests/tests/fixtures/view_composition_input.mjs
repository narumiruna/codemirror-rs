// node view_composition_input.mjs <archive-root> > view_composition_input.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'composition-input-'));
try {
    const {pins, install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Transaction} = await load('@codemirror/state');
    const {url} = install('@codemirror/view');
    const sourceModule = readFileSync(url, 'utf8');
    const planner = 'function applyDefaultInsert(view, change, newSel) {';
    const nodeSeam = 'function findCompositionNode(view, headPos) {';
    assert.equal(sourceModule.split(planner).length, 2);
    assert.equal(sourceModule.split(nodeSeam).length, 2);
    const patched = new URL('./composition-fixture.mjs', url);
    // Expose the pinned default planner and replace only DOM node lookup.
    writeFileSync(patched, sourceModule.replace(planner, 'export ' + planner)
        .replace(nodeSeam, nodeSeam + ' return view.fixtureCompositionNode; }\nfunction unusedDOMCompositionNode(view, headPos) {'));
    const {applyDefaultInsert} = await import(patched.href);
    console.log(JSON.stringify({packages: ['@codemirror/view', '@codemirror/state'].map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })}));
    const normalize = text => text.replace(/\r\n|\r/g, '\n');
    for (const {name, template, main = 0, from = 0, to = 0, insert, first = false,
        explicit = true, protectedLines, selectionBias = 0} of [
        {name: 'start and repeat at different lines', template: '前 a|\r\n😀 a|\ra|', insert: '中', first: true},
        {name: 'replace matching marked text and skip a mismatch', template: 'a😀x|\r\n字😀x|\ry|', from: -3, insert: '仮名'},
        {name: 'skip a second caret in the primary line', template: 'x| x|\r\nx|', main: 1, from: -1, insert: '安', first: true},
        {name: 'use the host composition node', template: 'x|\r\n👋 x|\rx|', from: -1, insert: '新', protectedLines: [1, 2]},
        {name: 'match logical CRLF and lone CR', template: 'a\r\nx|\n\r\naa\rx|', from: -2, insert: '外'},
        {name: 'edit ahead of the caret', template: 'a|😀x\r\n縄|😀x', from: 2, to: 3, insert: '木', selectionBias: -3},
        {name: 'map old selections if no browser selection is supplied', template: '前x|\n後x|', from: -1, insert: '放', explicit: false},
        {name: 'do not repeat a change more than ten units away', template: 'abcdefghijklmno|\nabcdefghijklmno|!!', from: -13, to: -11, insert: '舟'},
        {name: 'skip a candidate before the start of the document', template: '|\r\nabc|', main: 1, from: -3, insert: '空'},
        {name: 'single cursor and directional post-edit selection', template: '中文| x', insert: '文字', selectionBias: -2},
    ]) {
        const raw = template.replaceAll('|', '');
        const {byteAt} = projectedOffsets(raw);
        const anchors = [];
        let consumed = '';
        for (const part of template.split('|').slice(0, -1)) {
            consumed += part;
            anchors.push(normalize(consumed).length);
        }
        const initial = EditorState.create({doc: raw, selection: EditorSelection.create(
            anchors.map(at => EditorSelection.cursor(at)), main), extensions: EditorState.allowMultipleSelections.of(true)});
        const change = {from: anchors[main] + from, to: anchors[main] + to, insert: initial.toText(insert)};
        const baseEdit = initial.update({changes: change});
        const cursor = change.from + change.insert.length;
        const next = explicit ? EditorSelection.single(cursor, cursor + selectionBias) : null;
        const node = protectedLines && {from: initial.doc.line(protectedLines[0]).from, to: initial.doc.line(protectedLines[1]).to};
        const fixtureCompositionNode = node && {from: node.from, to: node.to + change.insert.length - (change.to - change.from)};
        const view = {state: initial, composing: true, inputState: {composing: 1, compositionFirstChange: first}, fixtureCompositionNode};
        const tr = applyDefaultInsert(view, change, next);
        const after = projectInput(raw, tr);
        const {byteAt: endAt} = projectedOffsets(after);
        const {byteAt: primaryAt} = projectedOffsets(projectInput(raw, baseEdit));
        const edits = [];
        tr.changes.iterChanges((from, to, _a, _b, text) => edits.push([byteAt(from), byteAt(to), text.toString()]), true);
        console.log(JSON.stringify({name, raw, anchors: anchors.map(byteAt), main,
            offer: [byteAt(change.from), byteAt(change.to), insert], first,
            selection: next && [primaryAt(next.main.anchor), primaryAt(next.main.head)],
            node: node && [byteAt(node.from), byteAt(node.to)],
            event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView, edits, after,
            ranges: tr.newSelection.ranges.map(r => [endAt(r.anchor), endAt(r.head)]), afterMain: tr.newSelection.mainIndex}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
