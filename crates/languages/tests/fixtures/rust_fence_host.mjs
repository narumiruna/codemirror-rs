// node rust_fence_host.mjs <offline archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'rust-fence-host-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {Language, ensureSyntaxTree, syntaxTree, matchBrackets, getIndentation, foldable} = await load('@codemirror/language');
    const {IterMode,NodeProp} = await load('@lezer/common');
    Date.now = () => 0;
    const line = 'fn f() { let n=1; } ';
    const doc = 'intro\n> ```rust\n> ' + line.repeat(130) + '\n> fn broken( { } '+line.repeat(225)+'\n> ```\n';
    const old = EditorState.create({doc,extensions:markdown({codeLanguages:()=>rustLanguage})});
    const stages = [];
    function snapshot(state) {
        let named, origin, segments;
        syntaxTree(state).iterate({mode:IterMode.IgnoreMounts,enter(n) {
            if (n.name !== 'FencedCode') return;
            const m = n.tree.prop(NodeProp.mounted);
            origin = n.from + m.overlay[0].from;
            segments = m.overlay.map(r => [n.from+r.from,n.from+r.to]);
            let h = 2166136261, depth = 0;
            m.tree.iterate({enter(n) {
                for (const v of [depth++,n.type.id,n.from+origin,n.to+origin,+!n.tree])
                    h = Math.imul(h ^ v,16777619);
            },leave(){depth--;}});
            named = h >>> 0;
        }});
        assert.ok(named !== undefined);
        assert.equal(segments.length, 2);
        const data = p => state.languageDataAt('commentTokens',p).map(v => v.line ?? null);
        const at = state.doc.toString().indexOf('{',origin);
        const hit = matchBrackets(state,at,1);
        assert.ok(hit.matched);
        const bounds = r => r ? [r.from,r.to] : null;
        const fence = state.doc.line(2);
        return {named,coverage:state.field(Language.state).context.treeLen,at,
            bracket:[bounds(hit.start),bounds(hit.end)],indent:getIndentation(state,segments[1][0]),
            fold:bounds(foldable(state,fence.from,fence.to)),gapData:data(segments[0][1]+1),
            bodyData:data(segments[1][0]+2)};
    }
    stages.push(snapshot(old));
    const edit = old.update({changes:{from:0,to:5,insert:'heading'}}).state;
    stages.push(snapshot(edit));
    assert.ok(ensureSyntaxTree(edit, edit.doc.length, Infinity));
    stages.push(snapshot(edit.update({}).state));
    assert.deepEqual(stages.map(s=>s.coverage), [3000,3002,edit.doc.length]);
    assert.deepEqual(snapshot(old), stages[0]);
    console.log(JSON.stringify({lang:'rust', host:'markdown', growing:false, doc, stages}));
} finally { rmSync(dir,{recursive:true,force:true}); }
