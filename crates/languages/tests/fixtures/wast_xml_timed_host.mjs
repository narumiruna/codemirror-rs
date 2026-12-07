// Real ParseWorker with a controlled timer queue and clock. No browser layout.
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'wast-xml-host-'));
try {
    let timer, clock=0, tick=0;
    globalThis.setTimeout=fn=>{timer=fn;return 1};
    globalThis.clearTimeout=()=>{timer=null};
    Date.now=()=>clock+=tick;
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {Language,ensureSyntaxTree,syntaxTree,syntaxTreeAvailable}=await load('@codemirror/language');
    const {EditorState}=await load('@codemirror/state');
    const {ViewPlugin}=await load('@codemirror/view');
    const inputs = {wast: ['(func $item)\n', ')'], rust: ['fn item() {}\n', 'fn ('],
        java: ['class Item {}\n', 'class !'], xml: ['<item/>\n', '<abc a=/>'], yaml: ['--- [item]\n', '--- [}']};
    for (const lang of (process.argv[3] ? [process.argv[3].slice(2)] : ['wast','xml'])) for(const invalid of [false,true]) {
        const recovered=lang==='yaml-recovered';
        if(recovered && invalid)continue;
        const mixed=recovered||lang==='yaml-mixed';
        const pkg=await load('@codemirror/lang-'+(mixed?'yaml':lang));
        const doc=recovered?Array(680).fill('--- [\ud801, value]').join('\n'):mixed ? '---\ntitle: ok\n---\n'+inputs.yaml[0].repeat(645)+(invalid?inputs.yaml[1]:'') : lang==='json' ? '[\n'+ '{"n":1},\n'.repeat(645) + (invalid ? '!]' : 'null]') : inputs[lang][0].repeat(645)+(invalid?inputs[lang][1]:'');
        let calls=0;
        const support=mixed?pkg.yamlFrontmatter({content:pkg.yamlLanguage.configure({strict:!recovered})}):pkg[lang+'Language'].configure({strict:true});
        const s=EditorState.create({doc,extensions:[support,EditorState.transactionFilter.of(tr=>{if(tr.effects.some(e=>e.is(Language.setState)))calls++;return tr})]});
        const ctx=s.field(Language.state).context;
        const view={state:s,hasFocus:true,viewport:{from:0,to:20},dispatch(spec){const tr=this.state.update(spec);this.state=tr.state;worker.update({view:this,docChanged:tr.docChanged,selectionSet:!!tr.selection})}};
        const plugin=Object.values(s.config.facets).flat().map(p=>p.value?.plugin).find(p=>p instanceof ViewPlugin);
        const worker=plugin.create(view),old=syntaxTree(s);
        const stage=ensureSyntaxTree(s,4200,Infinity); assert.ok(stage);assert.equal(old,syntaxTree(s));
        function snap(){const row=[syntaxTree(view.state).length,ctx.treeLen,calls,syntaxTreeAvailable(view.state,4200),worker.isWorking()];if(mixed){row.push(pkg.yamlLanguage.findRegions(view.state).map(r=>[r.from,r.to]),view.state.languageDataAt('commentTokens',5).length);}return row;}
        const start=snap(); tick=101; timer(); tick=0; const yielded=snap();
        let error=null; try {timer()}catch(e){error=Number(/^No parse at (\d+)$/.exec(e.message)[1])}
        const done=snap(); assert.equal(old,syntaxTree(s));
        console.log(JSON.stringify({lang,invalid,start,yielded,done,error}));
        worker.destroy();
    }
}finally{rmSync(dir,{recursive:true,force:true})}
