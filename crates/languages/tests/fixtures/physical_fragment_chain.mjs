// node physical_fragment_chain.mjs <offline archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'physical-chain-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {Tree, TreeFragment, NodeProp} = await load('@lezer/common');
    assert.equal(pins.get('@lezer/lr').version, '1.4.13');
    assert.equal(pins.get('@lezer/common').version, '1.5.7');
    assert.equal(pins.get('@codemirror/lang-wast').version, '6.0.2');
    assert.equal(pins.get('@codemirror/lang-xml').version, '6.1.0');
    assert.equal(pins.get('@lezer/xml').version, '1.0.6');
    const xml = await load('@codemirror/lang-xml'), wast = await load('@codemirror/lang-wast');
    assert.deepEqual(Object.keys(xml).sort(), ['autoCloseTags','completeFromSchema','xml','xmlLanguage']);
    assert.deepEqual(Object.keys(wast).sort(), ['wast','wastLanguage']);
    for (const attached of [false,true]) for (const [lang, p, form] of [['wast', wast.wastLanguage.parser, '(func (result i32) (i32.const 7)) '],
                                    ['xml', xml.xmlLanguage.parser, '<item title="'+'x'.repeat(300)+'">ok</item>\n']]) {
        let doc = form.repeat(Math.ceil(22000/form.length));
        const root = 'r'.repeat(1400);
        if (lang === 'xml') doc = `<${root}>${doc}</${root}><bad attr=></bad>`;
        // Retain a host-only range within one repeated list. Node positions
        // include this gap, but the tokenizer must not consume its units.
        let seam = doc.indexOf(form) + 45*form.length;
        const host = attached ? '' : '</root> ) host (';
        doc = doc.slice(0,seam) + host + doc.slice(seam);
        const rows = [], history = [];
        let fragments = [];
        const anchor = (target) => doc.indexOf(lang==='wast'?'i32.const 7':'title="xx',target) + (lang==='wast'?10:7);
        const middle = anchor(8000), head = anchor(600);
        function finish(job, target) {
            if (target !== null) job.stopAt(target);
            let tree;
            while (!(tree = job.advance())) {}
            return tree;
        }
        if (attached) fragments = TreeFragment.addTree(finish(p.startParse(doc),3000), [], true);
        const passes = [[[],null], [[[middle,1,'777']],14000], [[[head,1,'222']],4500],
                        [[[head+1,2,'3']],3000], [[],null]];
        // Edit again after the mixed-source EOF publication. In XML this
        // changes the last unit read by the long closing-tag tokenizer.
        const late = lang === 'xml' ? doc.indexOf('</'+root)+root.length+1 : anchor(18500);
        passes.push([[[late+3,1,lang === 'xml' ? 'z' : '5']],null]);
        for (const [edits, target] of passes) {
            const changes = [];
            let delta=0;
            for (const [a,n,s] of edits) {
                const b=a+delta;
                changes.push({fromA:a,toA:a+n,fromB:b,toB:b+s.length});
                doc=doc.slice(0,b)+s+doc.slice(b+n);
                delta+=s.length-n;
                if (b<seam) seam+=s.length-n;
            }
            fragments=TreeFragment.applyChanges(fragments,changes);
            const ranges=attached ? [{from:0,to:doc.length}] : [{from:0,to:seam},{from:seam+host.length,to:doc.length}];
            if (attached && edits.length) {
                // The deterministic stock attachment has a one-round edit quota.
                const first = p.startParse(doc, fragments);
                assert(!first.advance());
                if (first.parsedPos) {
                    const stage=finish(first, first.parsedPos-1);
                    fragments=TreeFragment.addTree(stage,fragments,true);
                }
            }
            const tree=finish(p.startParse(doc,fragments,ranges),target);
            const objects=[], physical=[], errors=[], shares=history.map(()=>[]);
            function index(t, at, depth) {
                const id=objects.length;
                for(let k=0;k<history.length;k++) if(history[k].has(t)) shares[k].push([id,history[k].get(t)]);
                objects.push(t);
                physical.push([depth,t instanceof Tree?t.type.id:-1,at,at+t.length,t instanceof Tree?t.prop(NodeProp.lookAhead)??0:0]);
                if(t instanceof Tree) t.children.forEach((c,i)=>index(c,at+t.positions[i],depth+1));
            }
            index(tree,0,0);
            let depth=0, count=0, hash=2166136261;
            tree.iterate({enter(n){
                for(const x of [depth++,n.type.id,n.from,n.to,+!n.tree]) hash=Math.imul(hash^x,16777619);
                count++;
                if(n.type.isError) errors.push([n.from,n.to]);
            },leave(){depth--}});
            rows.push({edits,target,ranges:ranges.map(r=>[r.from,r.to]),named:[count,hash>>>0],physical,errors,shares});
            history.push(new Map(objects.map((o,i)=>[o,i])));
            fragments=TreeFragment.addTree(tree,fragments,target!==null);
        }
        const final=rows.at(-2);
        // An object present in two donor trees cannot identify the source
        // fragment. Require both a Tree and a TreeBuffer exclusive to each
        // of at least three different publications in the same EOF result.
        const exclusive = final.shares.map((pairs,k) => pairs.filter(([i]) =>
            !final.shares.some((s,j) => j !== k && s.some(([id]) => id === i)))
            .map(([i]) => final.physical[i][1]));
        assert(exclusive.filter(terms=>terms.includes(-1) && terms.some(t=>t>=0)).length >= 3);
        if(lang==='xml') { assert(final.errors.length); assert(final.physical.some(p=>p[4]>25)); }
        console.log(JSON.stringify({lang,attached,form,host,rootLength:root.length,rows}));
    }
} finally {rmSync(dir,{recursive:true,force:true})}
