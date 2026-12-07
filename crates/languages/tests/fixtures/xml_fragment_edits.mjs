// node xml_fragment_edits.mjs <offline archive directory>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'xml-fragments-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {parser} = await load('@lezer/xml');
    const {TreeFragment, Tree} = await load('@lezer/common');
    const name = 'a'.repeat(1400);
    const comment = '<!--' + 'x'.repeat(509) + '-->';
    const source = '<root title="' + 'b'.repeat(1200) + '">\n<' + name + '>\n' + (comment + '\n').repeat(12) + '</' + name + '>\n</root>';
    // A long OpenTag must restore the current tag name. A moved whole
    // Element must not change it. Change, break, and repair the same tree.
    let doc = source, tree = parser.parse(doc);
    const rows = [];
    function objects(t, set) {
        set.add(t);
        if (t instanceof Tree) for (const c of t.children) objects(c, set);
        return set;
    }
    function summary(tree, old) {
        let depth = 0, n = 0, h = 2166136261, errors = 0;
        tree.iterate({enter(node) {
            for (const w of [depth++,node.type.id,node.from,node.to,Number(!node.tree)]) h = Math.imul(h ^ w,16777619);
            n++; if (node.type.isError) errors++;
        }, leave(){depth--}});
        const shared = [...objects(tree, new Set())].filter(o => old?.has(o));
        return {named:[n,h>>>0],errors,shared:shared.length};
    }
    function edit(from, to, insert) {
        let old = objects(tree, new Set());
        doc = doc.slice(0,from) + insert + doc.slice(to);
        const fragments = TreeFragment.applyChanges(TreeFragment.addTree(tree), [{fromA:from,toA:to,fromB:from,toB:from+insert.length}]);
        tree = parser.parse(doc,fragments);
        rows.push({from,to,insert,...summary(tree,old)});
    }
    const cold = summary(tree);
    // Change only the last unit of a long closing name. Objects that end
    // before the edit may still depend on it through tokenizer lookahead.
    const last = doc.indexOf('</' + name) + name.length + 1;
    const changed = doc.slice(0,last) + 'z' + doc.slice(last+1);
    const ahead = {at:last, ...summary(parser.parse(changed, TreeFragment.applyChanges(TreeFragment.addTree(tree),
        [{fromA:last,toA:last+1,fromB:last,toB:last+1}])),objects(tree,new Set()))};
    const at = doc.indexOf(comment, doc.indexOf(comment) + 6*comment.length) + 150;
    edit(at, at+1, 'YY');
    edit(doc.indexOf('</'+name), doc.indexOf('</'+name), '<kid bad>');
    edit(doc.indexOf(' bad>')+4, doc.indexOf(' bad>')+4, 'name');
    edit(doc.indexOf(' badname>'), doc.indexOf(' badname>')+9, '/>');
    edit(0, 0, '\n');
    edit(1, 1, '<!--prefix-->');
    // A forced stage becomes the first fragment. A mapped old fragment
    // extending beyond it stays after it, even if the ranges overlap.
    const before = tree, stages = [], offset = doc.indexOf(comment) + 140;
    const change = {fromA:offset,toA:offset+1,fromB:offset,toB:offset+3};
    let fragments = TreeFragment.applyChanges(TreeFragment.addTree(before), [change]);
    doc = doc.slice(0,offset) + 'ZZZ' + doc.slice(offset+1);
    for (const [target,quota] of [[5000,7],[6400,16],[doc.length,1000]]) {
        const p = parser.startParse(doc, fragments);
        if (target < doc.length) p.stopAt(target);
        let done;
        for (let i=0; i<quota && !done; i++) done=p.advance();
        const through = Math.min(p.parsedPos,target);
        if (through < target) p.stopAt(through);
        while (!done) done = p.advance();
        const fromHead = summary(done, objects(tree,new Set()));
        const fromTail = summary(done, objects(before,new Set()));
        stages.push({target,quota,through,...fromHead,tail:fromTail.shared});
        tree = done;
        fragments = TreeFragment.addTree(tree, fragments, through < doc.length);
    }
    console.log(JSON.stringify({source,cold,ahead,rows,offset,stages}));
} finally {rmSync(dir,{recursive:true,force:true})}
