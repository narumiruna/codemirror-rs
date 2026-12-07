// Audit recovered holders, including those below error nodes. Compare cold
// and fragment-based results: the outer LR parser can prune large reductions.
import {mkdtempSync,rmSync} from 'node:fs';import {join,resolve} from 'node:path';import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'yaml-recovered-mounts-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {yamlFrontmatter,yaml}=await load('@codemirror/lang-yaml');const {NodeProp,IterMode,TreeFragment} =await load('@lezer/common');
    for(const header of [false,true])for(const count of [1,20,220,680]){
        const doc=(header?'---\nx: ok\n---\n':'')+Array(count).fill('--- [\ud801, value]').join('\n');
        const parser=yamlFrontmatter({content:yaml()}).language.parser;
        let fragments=[];
        for(const cutoff of [3000,null]){
            const p=parser.startParse(doc,fragments);if(cutoff!==null && cutoff<doc.length)p.stopAt(cutoff);
            let tree;while(!(tree=p.advance())){}
            function signature(mode){let depth=0,n=0,h=2166136261;tree.iterate({mode,enter(t){for(const x of [depth++,t.type.id,t.from,t.to]) h=Math.imul(h^x,16777619);n++;},leave(){depth--;}});return [n,h>>>0];}
            const mounts=[];tree.iterate({mode:IterMode.IgnoreMounts,enter(t){if(t.tree?.prop(NodeProp.mounted)) mounts.push([t.name,t.from,t.to,t.tree.prop(NodeProp.mounted).tree.length]);}});
            console.log(JSON.stringify({header,count,cutoff,outer:signature(IterMode.IgnoreMounts),mixed:signature(0),mounts}));
            fragments=TreeFragment.addTree(tree,fragments,cutoff!==null && cutoff<doc.length);
        }
    }
}finally{rmSync(dir,{recursive:true,force:true})}
