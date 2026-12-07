// Check the actual installed plugin and its budget through reconfiguration.
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir=mkdtempSync(join(tmpdir(),'stylesheet-worker-pool-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {Compartment,EditorState}=await load('@codemirror/state');
    const {syntaxTree,syntaxParserRunning}=await load('@codemirror/language');
    const {css}=await load('@codemirror/lang-css'),{sass}=await load('@codemirror/lang-sass');
    const slot=new Compartment();
    const doc='/* comment */\n'.repeat(700);
    const {less}=await load('@codemirror/lang-less');
    const {json}=await load('@codemirror/lang-json');
    for(const [dialect,next] of [['css',css()],['less',less()],['scss',sass()],['sass',sass({indented:true})],['json',json()]]) {
        Date.now=()=>1000;
        let instance;
        const view={state:EditorState.create({doc,extensions:slot.of(css())}),viewport:{from:0,to:4100},hasFocus:false,
            plugin(p){assert(this.state.facet(p.extension.at(-1).facet).some(binding=>binding.plugin===p)); return instance??=p.create(this);},
            dispatch(spec){const tr=this.state.update(spec);this.state=tr.state;instance.update({view:this,docChanged:tr.docChanged,selectionSet:!!tr.selection});}};
        assert(syntaxParserRunning(view));
        // Deliver callbacks directly; cancel the unneeded host timer first.
        instance.destroy();
        let tick=0;Date.now=()=>++tick>2?4101:1000;
        instance.work({timeRemaining:()=>100});
        assert(instance.chunkBudget<=0);
        Date.now=()=>4101;
        view.dispatch({effects:slot.reconfigure(next)});
        syntaxParserRunning(view);
        const prior=syntaxTree(view.state);
        instance.destroy();instance.work({timeRemaining:()=>100});
        const unchanged=syntaxTree(view.state)===prior;
        assert(unchanged);
        const credit=[];
        view.hasFocus=true;
        for (const pos of [1,2,3]) {
            view.dispatch({selection:{anchor:pos}});
            const before=syntaxTree(view.state), budget=instance.chunkBudget;
            // At equality the old window still applies; three focused updates
            // pay down -101 ms. The first two cannot publish a tree.
            Date.now=()=>31000;
            instance.destroy(); instance.work({timeRemaining:()=>100});
            credit.push([budget,syntaxTree(view.state)!==before]);
        }
        assert.deepEqual(credit,[[-51,false],[-1,false],[49,true]]);
        console.log(JSON.stringify({dialect,unchanged,credit}));
        instance.destroy();
    }
} finally {rmSync(dir,{recursive:true,force:true});}
