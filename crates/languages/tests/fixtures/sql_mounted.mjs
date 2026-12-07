// node sql_mounted.mjs <offline archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'sql-fence-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {SQLDialect, sql} = await load('@codemirror/lang-sql');
    const {IterMode, NodeProp} = await load('@lezer/common');
    Date.now = () => 1000;
    const spec = {keywords:'select from as where', types:'dtype', identifierQuotes:'[«', specialVar:'@', operatorChars:'+'};
    const marker = new NodeProp();
    const dialect = SQLDialect.define(spec).configureLanguage({props:[marker.add({Identifier:7})]}, 'reports');
    const schema = {app:{users:['id','odd name']}};
    const support = sql({dialect,schema,upperCaseKeywords:true});
    const prefix = 'head😀\n\n> ```reports\n> select u.id from app.users as u where\n> (';
    const tail = ' @name «x« dtype);\n> ```\n\nend';
    const repeat = 3800;
    const doc = prefix + 'x '.repeat(repeat) + tail;
    const extensions = [markdown({codeLanguages:word=>word==='reports'?dialect.language:null}),support.support];
    const view = {state:EditorState.create({doc, extensions}),dispatch(spec){this.state=this.state.update(spec).state;}};
    let prev;
    function snap() {
        assert(forceParsing(view,view.state.doc.length));
        const doc = view.state.doc.toString(), rows=[];
        syntaxTree(view.state).iterate({mode:IterMode.IgnoreMounts,enter(n){
            const m = n.tree?.prop(NodeProp.mounted); if(n.name!=='FencedCode' || !m)return;
            const ranges=m.overlay.map(r=>[n.from+r.from,n.from+r.to]);
            const base=ranges[0][0], records = new Map(); let count=0, shared=0, hash=2166136261, depth=0;
            m.tree.iterate({enter(c){
                for(const v of [depth++,c.type.id,base+c.from,base+c.to,c.type.prop(marker)??0])hash=Math.imul(hash^v,16777619);
                const node=c.node, obj=node.tree||node.context.buffer, idx=node.tree?-1:node.index;
                if(prev?.records.get(obj)?.has(idx))shared++;
                if(!records.has(obj))records.set(obj,new Set()); records.get(obj).add(idx); count++;
            },leave(){depth--;}});
            rows.push({ranges,count,hash:hash>>>0,shared,same:m.tree===prev?.tree}); prev={tree:m.tree,records};
        }});
        const probes=['u.id','«x','@name'].map(text=>{
            const pos=doc.indexOf(text)+text.length;
            return view.state.languageDataAt('autocomplete',pos).map(source=>{
                const result=source(new CompletionContext(view.state,pos,true));
                return result && [result.from, result.to??null, result.options.map(c=>[c.label,c.type,c.apply??null])];
            });
        });
        return {rows,probes};
    }
    const steps=[snap()], edits=[];
    function edit(from,to,insert){view.dispatch({changes:{from,to,insert}});edits.push([from,to,insert]);steps.push(snap());}
    edit(0,0,'!');
    let pos=view.state.doc.toString().indexOf('(x ')+3200;
    edit(pos,pos,'q ');
    pos=view.state.doc.toString().indexOf('app.users');edit(pos,pos+9,'app.staff');
    pos=view.state.doc.length;edit(pos,pos,'?');
    assert(steps[2].rows[0].shared>500);assert.deepEqual(steps[2].probes[0][0][2].map(c=>c[0]),['id','odd name']);
    assert.equal(steps[3].probes[0][0],null);
    console.log(JSON.stringify({prefix,tail,repeat,edits,steps}));
} finally {rmSync(dir,{recursive:true,force:true});}
