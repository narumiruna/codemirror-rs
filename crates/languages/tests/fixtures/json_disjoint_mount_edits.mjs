// node crates/languages/tests/fixtures/json_disjoint_mount_edits.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch = mkdtempSync(join(tmpdir(), 'json-mount-edits-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {syntaxTree, forceParsing} = await load('@codemirror/language');
    const {NodeProp, IterMode} = await load('@lezer/common');
    const doc = ['head', '', '> ```json', '> {"x":', '> [1,2]}', '> ```', '', 'p'.repeat(180), '', '```json', '[3]', '```', '', 't'.repeat(180), '', 'tail'].join('\n');
    const view = {state: EditorState.create({doc, extensions: markdown({codeLanguages: n => n === 'json' ? jsonLanguage : null})}), dispatch(spec) { this.state = this.state.update(spec).state; }};
    let previous = [];
    const take = () => {
        assert(forceParsing(view, view.state.doc.length, 1000));
        const out = [], trees = [];
        syntaxTree(view.state).iterate({mode: IterMode.IgnoreMounts, enter(n) {
            const mount = n.tree?.prop(NodeProp.mounted);
            if (n.name !== 'FencedCode' || !mount) return;
            const ranges = mount.overlay.map(r => [n.from+r.from, n.from+r.to]);
            const origin = ranges[0][0]; let d = 0; const rows = [];
            mount.tree.iterate({enter(c) {rows.push([d++,c.type.id,origin+c.from,origin+c.to]);},leave(){d--;}});
            out.push({ranges, rows, shared: previous.includes(mount.tree)}); trees.push(mount.tree);
        }});
        previous = trees; return out;
    };
    const initial = take();
    const edits = [[2,2,'!'], [doc.indexOf('[1,2]')+2,doc.indexOf('[1,2]')+3,'10'], [doc.length+1,doc.length+1,' ']];
    const steps = edits.map(([from,to,insert]) => {view.dispatch({changes:{from,to,insert}}); return take();});
    assert.equal(initial[0].ranges.length,2);
    assert.deepEqual(steps.map(row=>row.map(m=>m.shared)), [[true,true],[false,true],[true,true]]);
    console.log(JSON.stringify({doc,initial,edits,steps}));
} finally { rmSync(scratch, {recursive: true, force: true}); }
