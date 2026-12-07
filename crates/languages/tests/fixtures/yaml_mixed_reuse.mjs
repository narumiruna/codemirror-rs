// Compare actual Tree identity (not equal ranges) before and after a body edit.
import {mkdtempSync,rmSync} from 'node:fs';import {join,resolve} from 'node:path';import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'yaml-mixed-reuse-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});const {yamlFrontmatter,yaml}=await load('@codemirror/lang-yaml');const {TreeFragment,NodeProp,IterMode,Tree}=await load('@lezer/common');
    const doc='---\nname: stock\n---\n'+Array(800).fill('--- [value, value]').join('\n');const parser=yamlFrontmatter({content:yaml()}).language.parser;
    const old=parser.parse(doc);
    function roots(tree){const roots=[tree];tree.iterate({mode:IterMode.IgnoreMounts,enter(n){const m=n.tree?.prop(NodeProp.mounted);if(m)roots.push(m.tree);}});return roots;}
    function objects(tree){const all=[];const pending=[tree];while(pending.length){const n=pending.pop();if(n instanceof Tree){all.push(n);pending.push(...n.children);}}return all;}
    for(const at of [9,doc.lastIndexOf('value')]){const next=doc.slice(0,at)+'X'+doc.slice(at+1);const f=TreeFragment.applyChanges(TreeFragment.addTree(old),[{fromA:at,toA:at+1,fromB:at,toB:at+1}]);const before=roots(old);const after=roots(parser.parse(next,f));console.log(JSON.stringify({at,sharing:after.map((t,i)=>{let donors=new Set(objects(before[i]));return [t===before[i],objects(t).filter(o=>donors.has(o)).length,objects(t).length];})}));}
}finally{rmSync(dir,{recursive:true,force:true})}
