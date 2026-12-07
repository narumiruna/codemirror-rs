// node lezer_fence_fragments.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const temp = mkdtempSync(join(tmpdir(),'lezer-fence-fragments-')), saved = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), temp, {offline:true});
    const {EditorState} = await load('@codemirror/state');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {Language, ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const rust = process.argv[3] === 'rust';
    const go = process.argv[3] === 'go';
    const language = go ? (await load('@codemirror/lang-go')).goLanguage : rust ? (await load('@codemirror/lang-rust')).rustLanguage
        : (await load('@codemirror/lang-lezer')).lezerLanguage;
    const {markdown} = await load('@codemirror/lang-markdown');
    Date.now = () => 0;
    for (const quote of ['', '> ']) for (const strict of [false,true]) for (const repeat of (go ? [460,820] : [310,640])) {
        const token = go ? 'n:=1; ' : rust ? 'let n=1; ' : '@digit | ';
        const lines = go ? ['```go','func head() {};','func main() { '+token.repeat(repeat)+' };','func end() {};','```'] : rust
            ? ['```rust','fn head() {}','fn main() { '+token.repeat(repeat)+' }','fn end() {}','```']
            : ['```lezer', "@top Main { 'head' }",'One { ( '+token.repeat(repeat)+' x ) }',"Tail { 'end' }",'```'];
        const doc = 'intro\n\n'+lines.map(s => quote+s).join('\n');
        const inner = language.configure({strict});
        let state = EditorState.create({doc,extensions:markdown({codeLanguages:()=>inner})}), prior = [];
        const stages = [['start'],['full'],['tail','end',repeat===(go?460:310)?'end'+'a'.repeat(1600):'renamed'],['head','head','heading'],['inside',go?'n:=1':rust?'n=1':'@digit',go?'longer:=2':rust?'longer=2':'@asciiLetter']];
        if (!strict) {
            const from = go || rust ? 'main() {' : 'One { (', broken = go || rust ? 'main( {' : 'One { )';
            stages.push(['break', from, broken], ['repair', broken, from]);
        }
        for (const [step,find,replacement] of stages) {
            let change = null;
            if (step==='full') {
                assert(ensureSyntaxTree(state,state.doc.length,Infinity));
                state = state.update({}).state;
            }
            if (find) {
                const from = state.doc.toString().indexOf(find);
                assert(from>=0); change = [from,from+find.length,replacement];
                state=state.update({changes:{from,to:from+find.length,insert:replacement}}).state;
            }
            let mounted, ranges;
            syntaxTree(state).iterate({mode:IterMode.IgnoreMounts, enter(n) {
                if(n.name==='FencedCode') {
                    const m = n.tree.prop(NodeProp.mounted);
                    mounted=m.tree; ranges=m.overlay.map(r=>[r.from+n.from,r.to+n.from]);
                }
            }});
            assert(mounted);
            const seen=[],shapes=[],shared=[];
            function visit(o,at,depth) {
                const j=prior.indexOf(o);
                if(j>=0) shared.push([seen.length,j]);
                seen.push(o);
                let hash = 0;
                if(o.buffer) {
                    hash = 2166136261;
                    for(const w of o.buffer) hash=Math.imul(hash^w,16777619)>>>0;
                }
                shapes.push([depth,o.children?o.type.id:-1,at,at+o.length,hash]);
                o.children?.forEach((c,i)=>visit(c,at+o.positions[i],depth+1));
            }
            visit(mounted,0,0);
            console.log(JSON.stringify({quote,strict,step,change,repeat,token,coverage:state.field(Language.state).context.treeLen,ranges,shapes,shared}));
            prior=seen;
        }
    }
} finally { Date.now = saved; rmSync(temp,{recursive:true,force:true}); }
