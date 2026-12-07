// node wast_xml_mounts.mjs <offline archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'wast-xml-mounts-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {Tree, NodeProp, TreeFragment, IterMode} = await load('@lezer/common');
    const wast = await load('@codemirror/lang-wast'), xml = await load('@codemirror/lang-xml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    assert.deepEqual(Object.keys(wast).sort(), ['wast','wastLanguage']);
    assert.deepEqual(Object.keys(xml).sort(), ['autoCloseTags','completeFromSchema','xml','xmlLanguage']);
    const rust = process.argv[3] === '--rust' && await load('@codemirror/lang-rust');
    for (const lang of (rust ? ['rust'] : ['wast','xml'])) for (const host of ['markdown','frontmatter']) for (const growing of [false,true]) {
        const inner = rust ? rust.rust() : lang === 'xml' ? xml.xml() : wast.wast();
        assert.equal(inner.language, rust ? rust.rustLanguage : lang === 'xml' ? xml.xmlLanguage : wast.wastLanguage);
        let calls = 0;
        const parser = (host === 'markdown' ? markdown({codeLanguages:()=>{calls++;return inner.language;}}) : yamlFrontmatter({content:inner})).language.parser;
        const form = rust ? 'fn f() { let n=1; } ' : lang === 'xml' ? '<item mode="ok">a</item> ' : '(func (result i32) (i32.const 7)) ';
        const name = 'r'.repeat(1400);
        // A short donor can become eligible after an insertion. The long
        // token/element in it is a standalone Tree, not a packed token.
        const short = form.repeat(8) + (rust ? '/*'+'q'.repeat(1200)+'*/' : lang==='xml' ? '<x a="'+'q'.repeat(1200)+'"/>' : '(func "'+'q'.repeat(1200)+'")') + form.repeat(35);
        const body = growing ? short : (lang === 'xml' ? `<${name}>` : '') + form.repeat(70) + (rust ? 'fn bad( {} ' : lang === 'xml' ? '<bad a=></bad>' : '(; bad') + form.repeat(180) + (lang === 'xml' ? `</${name}>` : '');
        const seam = body.indexOf(form, growing ? 1950 : 4200);
        const doc = host === 'markdown' ? 'intro\n> ```'+lang+'\n> '+body.slice(0,seam)+'\n> '+body.slice(seam)+'\n> ```\n' : '---\nk: intro\n---\n'+body;
        const buffers=[], ids=new Map();
        function bufferId(buffer) {
            const words=Array.from(buffer), key=words.join(',');
            if (!ids.has(key)) {ids.set(key,buffers.length); buffers.push(words);}
            return ids.get(key);
        }
        let text = doc, tree, objects = [];
        function sample(outer, prior) {
            let m, start, regions;
            outer.iterate({mode: IterMode.IgnoreMounts, enter(n) {
                if(n.name === 'Body' || n.name === 'FencedCode') {
                    m=n.tree.prop(NodeProp.mounted); start=n.from+(m.overlay?.[0].from??0);
                    regions=m.overlay?.map(r=>[n.from+r.from,n.from+r.to])??[[n.from,n.to]];
                }
            }});
            assert(m);
            const objects=[], shares=[], errors=[];
            const physical=[];
            let named=2166136261, depth=0;
            const hash=(h,w)=>Math.imul(h^w,16777619)>>>0;
            function walk(t,at,d) {
                const i=objects.push(t)-1, donor=prior.indexOf(t);
                if (donor>=0) shares.push([i,donor]);
                const isTree=t instanceof Tree;
                physical.push([d,isTree?t.type.id:-1,at,at+t.length,isTree?t.prop(NodeProp.lookAhead)??0:0,isTree?null:bufferId(t.buffer)]);
                if(isTree) t.children.forEach((c,j)=>walk(c,at+t.positions[j],d+1));
            }
            walk(m.tree,0,0);
            m.tree.iterate({enter(n){ for(const w of [depth++,n.type.id,n.from+start,n.to+start,+!n.tree]) named=hash(named,w); if(n.type.isError) errors.push([start+n.from,start+n.to]); },leave(){depth--}});
            return {objects, data:{start,regions,physical,named,errors,shares}};
        }
        const steps=[];
        const edits=growing ? [null,[form+form+'\n', form.repeat(160)+'\n']] : [null, ['intro','longer introduction'], [form.trimEnd(), rust ? 'fn other() { let n=2; }' : lang==='xml'?'<item mode="other">bb</item>':'(func (result i64) (i32.const 11))'], [rust ? 'fn bad( {} ' : lang==='xml'?'a=></bad>':'(; bad'+form,rust ? 'fn bad() {} ' : lang==='xml'?'a="x"></bad>':form]];
        if(growing && host==='frontmatter') edits[1]=[short.slice(-2*form.length),form.repeat(150)];
        for(const edit of edits) {
            let fr=[], change=null;
            if(edit){const pos=growing ? text.lastIndexOf(edit[0]) : text.indexOf(edit[0]); assert(pos>=0); change=[pos,pos+edit[0].length,edit[1]]; fr=TreeFragment.applyChanges(TreeFragment.addTree(tree),[{fromA:pos,toA:change[1],fromB:pos,toB:pos+edit[1].length}]); text=text.slice(0,pos)+edit[1]+text.slice(change[1]);}
            calls=0;
            tree=parser.parse(text,fr);
            const warm=sample(tree,objects), cold=sample(parser.parse(text),objects);
            steps.push({change,warm:warm.data,cold:cold.data}); objects=warm.objects;
        }
        assert(steps.some(r=>r.warm.shares.length && !r.cold.shares.length));
        if(!rust && !growing) assert(steps[0].warm.physical.some(p=>p[4]>=1400));
        const strict = inner.language.configure({strict:true});
        const strictParser = (host === 'markdown' ? markdown({defaultCodeLanguage:strict}) : yamlFrontmatter({content:strict})).language.parser;
        const head = host==='markdown'?'\x60\x60\x60\n':'---\nk: test\n---\n';
        const part = rust ? 'fn f() {} ' : lang==='xml'?'<node/>':'(func) ';
        const valid = head+part.repeat(800)+(host==='markdown'?'\n\x60\x60\x60':'');
        const pos = head.length + part.length*(rust ? 200 : 400), invalid = rust ? 'fn (' : lang==='xml'?'<a x=>':')';
        const fs = TreeFragment.applyChanges(TreeFragment.addTree(strictParser.parse(valid)), [{fromA:pos,toA:pos,fromB:pos,toB:pos+invalid.length}]);
        const broken = valid.slice(0,pos)+invalid+valid.slice(pos);
        let error;
        for(const fragments of [fs,[]]) assert.throws(()=>strictParser.parse(broken,fragments), e=>{
            if (!(e instanceof SyntaxError) || !/^No parse at (\d+)$/.test(e.message)) return false;
            const at=Number(e.message.slice(12)); if(error!==undefined) assert.equal(error,at); error=at; return true;
        });
        const stages=[];
        if(host==='markdown' && !growing) {
            calls=0;
            const partial=parser.startParse(doc); partial.stopAt(3000);
            let outer; while(!(outer=partial.advance())) {}
            const before=sample(outer,[]);
            stages.push({...before.data,selections:calls});
            calls=0;
            const edited='heading'+doc.slice(5);
            const fr=TreeFragment.applyChanges(TreeFragment.addTree(outer,[],true),[{fromA:0,toA:5,fromB:0,toB:7}]);
            const changed=parser.startParse(edited,fr); changed.stopAt(3002);
            let middle; while(!(middle=changed.advance())) {}
            const after=sample(middle,before.objects);
            stages.push({...after.data,selections:calls});
            calls=0;
            const full=parser.parse(edited,TreeFragment.addTree(middle,fr,true));
            stages.push({...sample(full,after.objects).data,selections:calls});
        }
        console.log(JSON.stringify({lang,host,growing,doc,steps,error,buffers,stages}));
    }
} finally { rmSync(dir,{recursive:true,force:true}); }
