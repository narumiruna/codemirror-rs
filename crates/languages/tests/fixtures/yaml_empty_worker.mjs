// The private context may cover zero units without being at EOF. Check both.
import {mkdtempSync,rmSync} from 'node:fs';import {join,resolve} from 'node:path';import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'yaml-empty-worker-'));
try {
    let cb=null,now=0;globalThis.setTimeout=f=>{cb=f;return 1;};globalThis.clearTimeout=()=>{cb=null;};Date.now=()=>now+=21;
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});const {Language,syntaxTree,syntaxTreeAvailable}=await load('@codemirror/language');const {yaml,yamlFrontmatter}=await load('@codemirror/lang-yaml');const {EditorState}=await load('@codemirror/state');const {ViewPlugin}=await load('@codemirror/view');
    for(const mixed of [false,true]){
        const view={hasFocus:true,viewport:{from:0,to:0},state:EditorState.create({extensions:[mixed?yamlFrontmatter({content:yaml()}):yaml()]})};let worker;
        view.dispatch=spec=>{const tr=view.state.update(spec);view.state=tr.state;worker.update({view,docChanged:tr.docChanged,selectionSet:!!tr.selection});};
        worker=Object.values(view.state.config.facets).flat().map(p=>p.value?.plugin).find(p=>p instanceof ViewPlugin).create(view);
        function sample(step){const {state}=view;console.log(JSON.stringify({mixed,step,ready:!!syntaxTreeAvailable(state,state.doc.length),end:syntaxTree(state).length,through:state.field(Language.state).context.treeLen,pending:worker.isWorking()}));}
        sample('empty');view.dispatch({changes:{from:0,insert:'x'}});sample('insert');view.dispatch({changes:{from:0,to:1}});sample('erase');if(cb){const f=cb;cb=null;f();}sample('wake');worker.destroy();
    }
}finally{rmSync(dir,{recursive:true,force:true});}
