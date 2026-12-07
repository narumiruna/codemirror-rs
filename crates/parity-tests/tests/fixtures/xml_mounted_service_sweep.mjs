// node xml_mounted_service_sweep.mjs <offline archive root> > xml_mounted_service_sweep.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'xml-services-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {foldable, getIndentation, indentNodeProp, LanguageSupport} = await load('@codemirror/language');
    const {xmlLanguage, completeFromSchema} = await load('@codemirror/lang-xml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const schema = completeFromSchema([{name:'root',top:true,children:['leaf']},{name:'leaf'}], [{name:'a',global:true,values:['v']}]);
    function snapshot(state) {
        const positions = [], folds = [];
        for (let pos = 0; pos <= state.doc.length; pos++) {
            const registered = state.languageDataAt('autocomplete', pos).includes(schema);
            const r = registered ? schema(new CompletionContext(state,pos,true)) : null;
            positions.push([getIndentation(state,pos),registered,r && [r.from,r.to ?? null,r.options.map(o => o.label)]]);
        }
        for (let i=1;i<=state.doc.lines;i++) {
            const line=state.doc.line(i), f=foldable(state,line.from,line.to);
            folds.push([line.from,line.to,f && [f.from,f.to]]);
        }
        return {positions,folds};
    }
    for (const [host,doc,needle,insert,configured] of [
        ['quote','> ```xml\n> <root a="&q\n> \n> value\n> "/>\n> ```','&q','&amp;',false],
        ['quote','> ```xml\n> <root>\n>  <\n> /\n> root>\n> ```','/','/child',false],
        ['quote','> ```xml\n> <root\n>  a\n>  =\n> "v">\n> ```','"v"','""',true],
        ['indented','>     <root>\n>      <leaf/>\n>     </root>\n>\n> prose','leaf/>','leaf>',false],
        ['list','- ```xml\n  <root><n\n   attr=x />\n  </root>\n- next','attr=x','attr="x"',false],
        ['yaml','---\nx: 1\n---\n<root a="v">\n <leaf\n  a=1 )/>\n</root>','x: 1','x: two',true],
        ['xml','<root>\n <leaf\n  a="v"/>\n</root>','"v"','1 )',true],
    ]) {
        const parser = configured ? xmlLanguage.configure({props:[indentNodeProp.add({Attribute: () => 17})]}) : xmlLanguage;
        const content = new LanguageSupport(parser,xmlLanguage.data.of({autocomplete:schema}));
        const extensions = host === 'xml' ? content : host === 'yaml' ? yamlFrontmatter({content}) : markdown({defaultCodeLanguage:content,completeHTMLTags:false});
        const state = EditorState.create({doc,extensions}), at = doc.indexOf(needle);
        const edited = state.update({changes:{from:at,to:at+needle.length,insert}}).state;
        console.log(JSON.stringify({host,doc,configured,edit:[at,at+needle.length,insert],before:snapshot(state),after:snapshot(edited)}));
    }
} finally { rmSync(dir, {recursive:true,force:true}); }
