// node template_body_fragments.mjs target/cm-reference/archives > template_body_fragments.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const root = mkdtempSync(join(tmpdir(), 'template-body-fragments-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline:true});
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {Language, LanguageSupport} = await load('@codemirror/language');
    const {Parser, TreeFragment} = await load('@lezer/common');
    let calls = [];
    class Body extends Parser {
        createParse(input, fragments, ranges) {
            calls.push({ranges:ranges.map(r=>[r.from,r.to]),fragments:fragments.map(f=>[f.from+f.offset,f.to+f.offset,f.from,f.to,f.openStart,f.openEnd])});
            return yamlLanguage.parser.startParse(input,fragments,ranges);
        }
    }
    const base = new LanguageSupport(new Language(yamlLanguage.data,new Body()));
    for (const kind of ['jinja','liquid','php']) {
        const pkg = await load('@codemirror/lang-' + kind);
        const parser = pkg[kind](kind === 'php' ? {baseLanguage:base.language} : {base}).language.parser;
        const gap = kind === 'php' ? '<?= $x ?>' : '{{ x }}';
        const doc = gap + '\nkey: "' + 'a'.repeat(132) + gap + 'b'.repeat(136) + gap + 'end"\n';
        const mid = doc.indexOf(gap,gap.length), end = mid+gap.length;
        for (const [from,to,insert] of [[mid+1,mid+2,' '],[end-2,end,''],[mid+3,mid+4,'wide'],[127,128,'x'],[128,129,'x'],[0,1,'x'],[0,0,' '.repeat(doc.length+1)],[0,mid,''],[doc.length-1,doc.length,'!']]) {
            const tree = parser.parse(doc);
            calls = [];
            parser.parse(doc.slice(0,from)+insert+doc.slice(to), TreeFragment.applyChanges(TreeFragment.addTree(tree),[{fromA:from,toA:to,fromB:from,toB:from+insert.length}]));
            assert.equal(calls.length,1);
            console.log(JSON.stringify({kind,doc,from,to,insert,...calls[0]}));
        }
    }
} finally {rmSync(root,{recursive:true,force:true});}
