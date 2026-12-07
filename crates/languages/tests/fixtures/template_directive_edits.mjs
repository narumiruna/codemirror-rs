// node template_directive_edits.mjs target/cm-reference/archives > template_directive_edits.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch=mkdtempSync(join(tmpdir(),'template-directive-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const {EditorState}=await load('@codemirror/state');
    const {NodeProp,IterMode}=await load('@lezer/common');
    const {ensureSyntaxTree,foldable,getIndentation}=await load('@codemirror/language');
    const {highlightTree,tags}=await load('@lezer/highlight');
    for (const kind of ['angular','vue']) {
        const api=await load('@codemirror/lang-'+kind);
        const attr=kind==='angular'?'[item]':':item';
        const event=kind==='angular'?'(click)':'@click';
        const cases=[
            [`<p ${attr}="one" ${event}="go()">{{two}}</p>`,'one',''],
            [`<p ${attr}="one" ${event}="go()">{{two}}</p>`,'one"','one'],
            [`<p ${attr}="one" ${event}="go()">{{two}}</p>`,'"one"','obj.key'],
            [`<p ${attr}="one" ${event}="go()">{{two}}</p>`,'item',''],
            [`<p ${attr}="one" ${event}="go()">{{two}}</p>`,'two',''],
            [`<p ${attr}="one" ${event}="go()">{{two}}</p>`,'}}','}'],
            [`<p ${attr}="one" ${event}="go()">{{two}}</p>`,'one" '+event+'="go()">{{two',''],
            [`text <p title="before {{one}} after">{{two}} {{three}}</p>`,'before {{one}} after','{{'],
            [`<p ${event}="fire()">ok</p>`,event.slice(1), ''],
            [`<p ${attr}="[\n  1,\n  2\n]">{{ f(\n  x\n) }}</p>`,']"','"'],
            ['<p>text {{first}} &amp; {{next</p>','next',''],
            ...(kind === 'angular' ? [
                ['<comp [title=name></comp>', 'name', '"name"'],
                ['<comp [="name"></comp>', '[', '[key]'],
                ['<comp [(model="state"></comp>', 'model', 'model)]'],
                ['<comp [(model.]="state"></comp>', '.', ')'],
                ['<comp *=run></comp>', 'run', '"run"'],
                ['<comp *="run()', 'run()', 'run()">'],
                ['<main [title]="user.', 'user.', 'user.a">'],
            ] : []),
        ];
        function mounts(s) {
            const tree=ensureSyntaxTree(s,s.doc.length,5000), groups=[];
            tree.iterate({mode:IterMode.IgnoreMounts,enter(node){
                const region=node.tree?.prop(NodeProp.mounted); if (!region) return;
                const rows=[],scripts=[];
                region.tree.iterate({mode:IterMode.IgnoreMounts,enter(inner){
                    const a=node.from+inner.from,b=node.from+inner.to;
                    rows.push([inner.name,a,b]);
                    const js=inner.tree?.prop(NodeProp.mounted); if(js) scripts.push([js.tree.type.name,a,b]);
                }});
                groups.push({rows,scripts});
            }});
            return groups;
        }
        function services(s) {
            const tree=ensureSyntaxTree(s,s.doc.length,5000), marks=Array(s.doc.length).fill('-');
            // Compare stock tags, including the absence of a tag on a recovery token.
            const ids=new Map([[tags.brace,'B'],[tags.content,'C'],[tags.variableName,'V'],[tags.attributeValue,'A']]);
            highlightTree(tree,{style:set=>ids.get(set[0]) ?? null},(a,b,tag)=>marks.fill(tag,a,b));
            const lines=Array.from({length:s.doc.lines},(_,i)=>{
                const {from,to}=s.doc.line(i+1), f=foldable(s,from,to);
                return [from,to,f && [f.from,f.to],getIndentation(s,from)];
            });
            return {marks:marks.join(''),lines};
        }
        for (const [doc,del,insert] of cases) {
            const at=doc.indexOf(del),s=EditorState.create({doc,extensions:api[kind]()}); assert(at>=0);
            const edit=s.update({changes:{from:at,to:at+del.length,insert}}).state;
            const before=mounts(s), after=mounts(edit);
            assert.deepEqual(mounts(edit.update({changes:{from:at,to:at+insert.length,insert:del}}).state),before);
            console.log(JSON.stringify({kind,doc,at,del,insert,before,after,services:[services(s),services(edit)]}));
        }
    }
} finally {rmSync(scratch,{recursive:true,force:true});}
