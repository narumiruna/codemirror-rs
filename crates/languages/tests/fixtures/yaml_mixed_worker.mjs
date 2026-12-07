// Run the stock worker against a controlled clock and observed state transactions.
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'yaml-mixed-worker-'));
try {
    let timer=null, now=0, tick=0;
    globalThis.setTimeout=fn=>{timer=fn;return 1};globalThis.clearTimeout=()=>{timer=null};
    Date.now=()=>now+=tick;
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {yamlFrontmatter,yaml,yamlLanguage}=await load('@codemirror/lang-yaml');
    const {Language,ensureSyntaxTree,syntaxTree,syntaxTreeAvailable,getIndentation,foldable,bidiIsolates}=await load('@codemirror/language');
    const {EditorState,Compartment,Text}=await load('@codemirror/state');
    const {ViewPlugin,Direction}=await load('@codemirror/view');
    const {IterMode,NodeProp}=await load('@lezer/common');
    const slot=new Compartment();
    for(const header of [false,true]){
        const lines=[...(header?['---','x: [1, 2]','---']:[]),...Array(680).fill('--- [\ud801, value]')];
        const bidi=bidiIsolates({alwaysIsolate:true});
        const doc=Text.of(lines), mixed=yamlFrontmatter({content:yaml()}), view={hasFocus:true,viewport:{from:0,to:85}};
        let worker, calls=0;
        function dispatch(spec){const tr=view.state.update(spec);view.state=tr.state;worker.update({view,docChanged:tr.docChanged,selectionSet:!!tr.selection});}
        view.dispatch=dispatch;tick=21;
        view.state=EditorState.create({doc,extensions:[slot.of(mixed),bidi,EditorState.transactionFilter.of(tr=>{if(tr.effects.some(e=>e.is(Language.setState)))calls++;return tr})]});tick=0;
        const plugin=Object.values(view.state.config.facets).flat().map(p=>p.value?.plugin).find(p=>p instanceof ViewPlugin);
        worker=plugin.create(view);
        function sample(step,extra={}) {
            const state=view.state, tree=syntaxTree(state), context=state.field(Language.state).context;
            const mounts=[];tree.iterate({mode:IterMode.IgnoreMounts,enter(n){const m=n.tree?.prop(NodeProp.mounted);if(m)mounts.push([n.name,n.from,n.to,m.tree.length]);}});
            let hash=2166136261,count=0,depth=0;
            tree.iterate({enter(n){for(const x of [depth++,n.type.id,n.from,n.to])hash=Math.imul(hash^x,16777619);count++;},leave(){depth--;}});
            const probes=[0,5,12,19,55,3000].map(at=>[at, !!state.languageDataAt('commentTokens',at).length, getIndentation(state,at), yamlLanguage.isActiveAt(state,at)]);
            const fold=foldable(state,0,state.doc.line(1).to);
            const marks=[];
            const iter=bidi[0].create({...view,state,textDirection:Direction.LTR,visibleRanges:[{from:0,to:60},{from:2995,to:3010}]}).decorations.iter();
            for(;iter.value;iter.next())marks.push([iter.from,iter.to,iter.value.spec.attributes.dir]);
            console.log(JSON.stringify({header,step,...extra,marks,through:context.treeLen,end:tree.length,ready:!!syntaxTreeAvailable(state,3000),calls,mounts,tree:[count,hash>>>0],probes,fold:fold?[fold.from,fold.to]:null}));
        }
        function deliver(tickSize){tick=tickSize;let cb=timer;timer=null;assert.ok(cb);cb();tick=0;}
        sample('mount');
        assert.ok(ensureSyntaxTree(view.state,3000,Infinity));sample('private');
        deliver(101);sample('yield');
        deliver(0);sample('eof');
        tick=21;dispatch({changes:{from:0,insert:Text.of(['# added',''])}});tick=0;sample('edit');
        deliver(0);sample('repair');
        tick=21;dispatch({effects:slot.reconfigure(yaml())});tick=0;sample('standalone');
        deliver(0);sample('standalone wake');
        tick=21;dispatch({effects:slot.reconfigure(mixed)});tick=0;sample('reattach');
        deliver(0);sample('wrapper wake');
        worker.destroy();
    }
}finally{rmSync(dir,{recursive:true,force:true})}
