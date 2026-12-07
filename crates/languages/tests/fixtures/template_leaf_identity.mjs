// Compare mounted tree identity, not named tree equality.
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch=mkdtempSync(join(tmpdir(),'template-leaf-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const {EditorState}=await load('@codemirror/state');
    const {syntaxTree,forceParsing}=await load('@codemirror/language');
    const {NodeProp,IterMode}=await load('@lezer/common');
    Date.now=()=>1;
    function leaves(tree,out=[]) {
        tree.iterate({mode:IterMode.IgnoreMounts,enter(n) {
            const m=n.tree?.prop(NodeProp.mounted); if (!m) return;
            if (m.tree.type.name==='Script') out.push(m.tree);
            leaves(m.tree,out);
        }});
        return out;
    }
    const script='<script>let p=1;</script>';
    for (const kind of ['angular','vue','jinja','liquid','php']) {
        const api=await load('@codemirror/lang-'+kind);
        for (const [name,dots,edit] of [['large-tail',4200,'tail'],['large-middle',4200,'middle'],['small-tail',40,'tail'],['large-body',4200,'body'],['large-immediate',4200,'adjacent'],['large-shift',4200,'before']]) {
            const pad='<!--'+'.'.repeat(dots)+'-->';
            const doc= edit==='before'? '<p>start</p>'+pad+'<b>guard</b>'+script : (edit==='middle'? '<p>start</p><i>'+'.'.repeat(60)+'</i>':'')+script+'<b>guard</b>'+pad+'<p>end</p>';
            const at=edit==='body'?doc.indexOf('1'):edit==='adjacent'?script.length:edit==='before'?4:doc.lastIndexOf('end');
            const insert=edit==='adjacent'?' ':edit==='before'?'zz':'2', del=edit==='adjacent'?0:1;
            const view={state:EditorState.create({doc,extensions:api[kind]()}),dispatch(spec){this.state=this.state.update(spec).state;}};
            forceParsing(view,doc.length,5000);
            const [before]=leaves(syntaxTree(view.state));
            view.dispatch({changes:{from:at,to:at+del,insert}});
            forceParsing(view,view.state.doc.length,5000);
            const [after]=leaves(syntaxTree(view.state));
            if(!before||!after) throw new Error('missing Script');
            console.log(JSON.stringify({kind,name,dots,at,del,insert,same:before===after}));
        }
    }
} finally {rmSync(scratch,{recursive:true,force:true});}
