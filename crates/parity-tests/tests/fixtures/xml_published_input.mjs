// node xml_published_input.mjs <offline archive root> > xml_published_input.jsonl
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'xml-published-input-'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    appendFileSync(install('@codemirror/view').url, '\nexport {applyDOMChangeInner};\n');
    const {applyDOMChangeInner} = await load('@codemirror/view');
    const {EditorState, Text, Transaction} = await load('@codemirror/state');
    const {Language, forceParsing} = await load('@codemirror/language');
    const {xml} = await load('@codemirror/lang-xml');
    // Isolate decisions made with a published full tree, not machine clock speed.
    Date.now = () => 1000;
    for (const [piece, count, before, after, key, spaces = 0, publish = true] of [
        [' ', 65536, '<根', '', '>'],
        ['<x/>', 6000, '<根', '', '>'],
        [' ', 65536, '<根', '</根>', '>'],
        ['<!--😀-->', 8000, '<root><', '>', '/'],
        ['', 0, '<r', '</r>', '>', 4000, false],
        ['', 0, '<r', '', '>', 4000, false],
        ['', 0, '<r', '</r>', '>', 4000, true],
    ]) {
        const prefix = piece.repeat(count), at = prefix.length + before.length;
        const events = [], coverage = [];
        const tail = ' '.repeat(spaces) + after;
        const view = {state:EditorState.create({doc:prefix + before + tail, selection:{anchor:at}, extensions:xml()}),
            composing:false, inputState:{composing:-1},
            dispatch(value) {
                for (const step of Array.isArray(value) ? value : [value]) {
                    const tr = step.startState ? step : this.state.update(step);
                    this.state = tr.state;
                    if (tr.docChanged) {
                        coverage.push(this.state.field(Language.state).context.treeLen);
                        events.push(tr.annotation(Transaction.userEvent));
                    }
                }
            }};
        if (publish) assert(forceParsing(view, view.state.doc.length));
        assert(applyDOMChangeInner(view, {from:at,to:at,insert:Text.of([key])}, null));
                const result = view.state.doc.sliceString(prefix.length);
        assert(!spaces || result.endsWith(tail));
        console.log(JSON.stringify({piece,count,before,after,key,spaces,publish,events,coverage,
            head:view.state.selection.main.head, result:spaces ? result.slice(0, -tail.length) : result}));
    }
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
