// node wast_multi_fragment.mjs <offline archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'wast-fragments-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline:true});
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {TreeFragment} = await load('@lezer/common');
    const gap = ' '.repeat(50), sep = `${gap}(sep)${gap}`;
    const apps = [4097,1200,4099].map(n => `(func "${'x'.repeat(n)}🦀")`);
    const source = 'x' + sep + apps.join(sep+'x'+sep) + sep + 'x';
    const positions = [...source.matchAll(/(?:^| )x(?: |$)/g)].map(m=>source.indexOf('x',m.index));
    assert.equal(positions.length,4);
    const nodes = tree => tree.topNode.getChildren('App').filter(n=>n.getChild('String'));
    const rows = tree => {const out=[];let depth=0;tree.iterate({enter:n=>{out.push([depth++,n.type.id,n.from,n.to,Number(!n.tree)])},leave:()=>{depth--}});return out};
    const read = s => ensureSyntaxTree(s,s.doc.length,Infinity);
    for (const strict of [false,true]) {
        const language=wastLanguage.configure({strict});
        const seed=EditorState.create({doc:source,extensions:language});
        const first=read(seed), initial=nodes(first);
        assert.equal(initial.length,3);assert(initial.every(n=>n.tree));
        for (const which of ['all', 'left', 'right', 'interior']) for (const shift of [false,true]) for (const touch of [false,true]) {
            const selected = which === 'all' ? positions : [positions[{left:0, right:3, interior:1}[which]]];
            const edits=selected.map(from=>({from,to:from+1,insert:shift ? 'yy' : 'y'}));
            if(touch) {const at=initial[1].from+19; edits.push({from:at,to:at+1,insert:'z'})}
            edits.sort((a,b)=>a.from-b.from);
            const updated=seed.update({changes:edits}).state;
            const changed=read(updated);
            const kept=nodes(changed).map((node,i)=>node.tree===initial[i].tree);
            assert.deepEqual(kept,[true,!touch,true]);
            const ranges=[];seed.changes(edits).iterChangedRanges((fromA,toA,fromB,toB)=>ranges.push({fromA,toA,fromB,toB}));
            const direct=language.parser.parse(updated.doc.toString(),TreeFragment.applyChanges(TreeFragment.addTree(first),ranges));
            assert.deepEqual(rows(changed),rows(direct));assert.deepEqual(nodes(direct).map((n,i)=>n.tree===initial[i].tree),kept);
            assert.equal(read(seed),first);
            console.log(JSON.stringify({strict,which,shift,touch,edits,kept,rows:rows(changed)}));
        }
    }
} finally {rmSync(root,{recursive:true,force:true})}
