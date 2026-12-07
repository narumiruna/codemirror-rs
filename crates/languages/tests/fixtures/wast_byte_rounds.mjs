// node wast_byte_rounds.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const root = mkdtempSync(join(tmpdir(),'wast-byte-rounds-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]),root,{offline:true});
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {TreeFragment} = await load('@lezer/common');
    const rows = {};
    for (const [name, repeats, stops] of [
        ['ensure',12000,[3000,5000,100359]], ['scroll',12000,[3000,110359,120000]],
        ['crlf',500,[3000,3110]], ['views',1200,[3000,8000,10000]],
        ['inFlight',1200,[3000,8000]], ['reset',12000,[3000,5000]], ['invalidated',12000,[3000,5000]],
    ]) {
        let fragments=[], previous=[];
        let doc=(name==='reset' || name==='invalidated' ? ')' : '') + '(func $f)\n'.repeat(repeats);
        for (const stop of stops) {
            if(name==='invalidated' && stop===5000) {
                doc=doc.slice(0,3001).replaceAll('$f','$g')+doc.slice(3001);
                fragments=TreeFragment.applyChanges(fragments,[{fromA:0,toA:3001,fromB:0,toB:3001}]);
                assert.equal(fragments.length,0);
            }
            const p=wastLanguage.parser.startParse(doc,fragments);
            if(stop<doc.length) p.stopAt(stop);
            let live=0, tree;
            do {
                // The native round quota counts live advances. Closing an
                // already reached cutoff uses output work, not a live round.
                const before=p.parsedPos;
                tree=p.advance();
                if(before<=stop) live++;
                if(name==='inFlight' && stop===8000 && p.parsedPos===4959) rows.pending=live;
            } while(!tree);
            rows[name+stop]=live;
            if (name==='reset' || name==='invalidated') {
                const objects=[], originals=[], shared=[];
                function visit(node,at,depth) {
                    const old=previous.indexOf(node);
                    if(old>=0) shared.push([objects.length,old]);
                    originals.push(node);
                    objects.push([depth,node.children ? node.type.id : -1,at,at+node.length]);
                    if(node.children) node.children.forEach((child,i)=>visit(child,at+node.positions[i],depth+1));
                }
                visit(tree,0,0);
                rows[name+'Objects'+stop]=objects;
                rows[name+'Shared'+stop]=shared;
                previous=originals;
            }
            fragments=TreeFragment.addTree(tree,fragments,stop<doc.length);
            if(name==='inFlight' && stop===3000) {
                const after=TreeFragment.applyChanges(fragments,[{fromA:0,toA:0,fromB:0,toB:1}]);
                const edit=wastLanguage.parser.startParse(')'+doc,after);
                edit.stopAt(4960);
                let rounds=0,out;
                do { if(edit.parsedPos<=4960) rounds++; out=edit.advance(); } while(!out);
                rows.prepend={rounds,tree:out.length,gaps:after.map(f=>[f.from,f.to,f.offset,f.openStart,f.openEnd])};
            }
        }
    }
    assert(rows.pending>0);
    console.log(JSON.stringify(rows));
} finally { rmSync(root,{recursive:true,force:true}); }
