// node stylesheet_physical.mjs <SRI-pinned archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'style-publication-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {Tree, TreeFragment, NodeProp, IterMode} = await load('@lezer/common');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {html} = await load('@codemirror/lang-html');
    const {angular} = await load('@codemirror/lang-angular');
    const {vue} = await load('@codemirror/lang-vue');
    Date.now = () => 1000;
    for (const dialect of ['css','less','scss','sass']) {
        const indented = dialect === 'sass', kind = dialect === 'scss' ? 'sass' : dialect;
        const api = await load('@codemirror/lang-'+kind), factory = api[kind];
        const support = factory({indented}), language = support.language;
        const options = Object.keys(api).sort();
        assert.deepEqual(options,[kind,kind+'Language',kind+'CompletionSource',...(kind==='css'?['defineCSSCompletionSource']:[])].sort());
        assert.equal(factory({indented}).language,language);
        const data = ext => EditorState.create({doc:'a{}',extensions:ext}).languageDataAt('autocomplete',1).map(s=>s===api[kind+'CompletionSource']);
        console.log(JSON.stringify({dialect,options,exported:language===api[kind+'Language'], bare:data(language),support:data(support),double:data([support,factory({indented})])}));
        for (const host of ['root','markdown','frontmatter','html','angular','vue']) for (const count of [3,600]) {
            const part = indented?'a\n  z: 0':'a{z:0}';
            const line = '/*'+'q'.repeat(count===3?20:1120)+'*/';
            const body = line+'\n'+(part+'\n').repeat(count)+(indented?'b\n  color: red':'b{color:red}');
            const doc = host==='root'? body : host==='markdown'? 'intro\n> ```probe\n'+body.split('\n').map(l=>'> '+l).join('\n')+'\n> ```' : host==='frontmatter'?'---\nx: y\n---\n'+body:'<style>'+body+'</style>';
            function forHost(lang) {
                if (host==='root') return lang.parser;
                if (host==='markdown') return markdown({codeLanguages:()=>lang}).language.parser;
                if (host==='frontmatter') return yamlFrontmatter({content:lang}).language.parser;
                const base=html({nestedLanguages:[{tag:'style', parser:lang.parser}]});
                return (host==='html'?base:{angular,vue}[host]({base})).language.parser;
            }
            const parser = forHost(language);
            const inspect = (outer,previous) => {
                let tree = outer, start=0;
                if (host!=='root') outer.iterate({mode:IterMode.IgnoreMounts,enter(n){if(n.name==='Body'||n.name==='FencedCode'||n.name==='StyleText') {const m=n.tree.prop(NodeProp.mounted); assert(m);tree=m.tree;start=n.from+(m.overlay?.[0].from??0);}}});
                let named=2166136261,depth=0, objects=[], shares=[],shape=2166136261;
                const h=(a,w)=>Math.imul(a^w,16777619)>>>0;
                tree.iterate({enter(n){for(const w of [depth++,n.type.id,start+n.from,start+n.to]) named=h(named,w);},leave(){depth--;}});
                function walk(t,at,d){const i=objects.push(t)-1,j=previous.indexOf(t),isTree=t instanceof Tree;
                    if(j>=0) shares.push([i,j]);
                    for(const w of [d,isTree?t.type.id:-1,at,at+t.length,isTree?t.prop(NodeProp.contextHash)??0:0]) shape=h(shape,w);
                    if(isTree) t.children.forEach((c,i)=>walk(c,at+t.positions[i],d+1)); else for(const w of t.buffer) shape=h(shape,w);
                }
                walk(tree,0,0);return {objects,row:{named,shape,shares}};
            };
            const before=parser.parse(doc), prior=inspect(before,[]);
            const at=doc.lastIndexOf('red'), next=doc.slice(0,at)+'blue'+doc.slice(at+3);
            const fragments=TreeFragment.applyChanges(TreeFragment.addTree(before),[{fromA:at,toA:at+3,fromB:at,toB:at+4}]);
            const warm=inspect(parser.parse(next,fragments),prior.objects).row, cold=inspect(parser.parse(next),prior.objects).row;
            assert.equal(warm.named,cold.named);
            const find = indented ? '  z: 0' : 'a{z:0}', replace = indented ? '    z: 0' : 'a b{z:0}';
            const pos=doc.indexOf(find, doc.indexOf(find)+Math.floor(count/2)*find.length);
            assert(pos>=0);
            const mid=doc.slice(0,pos)+replace+doc.slice(pos+find.length);
            const changed=TreeFragment.applyChanges(TreeFragment.addTree(before),[{fromA:pos,toA:pos+find.length,fromB:pos,toB:pos+replace.length}]);
            const shifted=inspect(parser.parse(mid,changed),prior.objects).row;
            assert.equal(shifted.named, inspect(parser.parse(mid),[]).row.named);
            const strictLanguage = language.configure({strict:true});
            const strictParser = forHost(strictLanguage);
            const invalid=doc.slice(0,at)+']'+doc.slice(at+3);
            const f=TreeFragment.applyChanges(TreeFragment.addTree(strictParser.parse(doc)),[{fromA:at,toA:at+3,fromB:at,toB:at+1}]);
            const badTree=parser.parse(invalid,TreeFragment.applyChanges(TreeFragment.addTree(before),[{fromA:at,toA:at+3,fromB:at,toB:at+1}]));
            const bad=inspect(badTree,prior.objects), recovered=bad.row;
            const fixed=inspect(parser.parse(doc,TreeFragment.applyChanges(TreeFragment.addTree(badTree),[{fromA:at,toA:at+1,fromB:at,toB:at+3}])),bad.objects).row;
            assert.equal(fixed.named,prior.row.named);
            assert.equal(recovered.named,inspect(parser.parse(invalid),[]).row.named);
            let offset;
            for(const fr of [f,[]]) assert.throws(()=>strictParser.parse(invalid,fr),e=>{
                if(!(e instanceof SyntaxError)||!/^No parse at (\d+)$/.test(e.message))return false;
                const n=Number(e.message.slice(12)); if(offset!=null)assert.equal(offset,n);offset=n;return true;
            });
            let partial;
            if (host==='root' && count===600) {
                const at=doc.indexOf('0'),input=doc.slice(0,at)+']'+doc.slice(at+1);
                const state=EditorState.create({doc:input,extensions:support});
                const start=inspect(syntaxTree(state),[]);
                const ready=ensureSyntaxTree(state,input.length,20);
                partial={start:start.row,ready:inspect(ready,start.objects).row};
            }
            console.log(JSON.stringify({dialect,host,count,part,before:prior.row,warm,cold,mid:[pos,find.length,replace],shifted,offset,recovered,fixed,partial}));
        }
        const text=(indented?'a\n  z: 0\n':'a{z:0}\n').repeat(1100);
        const start=EditorState.create({doc:text,extensions:support});
        const published=syntaxTree(start), ready=ensureSyntaxTree(start,text.length,20);
        assert.notEqual(ready,published);
        const selected=start.update({selection:{anchor:1}}).state;
        console.log(JSON.stringify({dialect,private:true, published:published.length,ready:ready.length,adopted:syntaxTree(selected)===ready,retained:syntaxTree(start)===published}));
    }
} finally {rmSync(dir,{recursive:true,force:true});}
