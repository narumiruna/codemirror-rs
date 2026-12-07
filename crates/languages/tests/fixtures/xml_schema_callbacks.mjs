// node xml_schema_callbacks.mjs <offline archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(),'xml-schema-callbacks-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {xmlLanguage, xml, completeFromSchema} = await load('@codemirror/lang-xml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    for(const host of ['direct','markdown','frontmatter']) {
        const log=[];
        const callbacks={info(item){log.push(['info',item.label]); return item.label+' details'},
            apply(view,item,from,to){ log.push(['apply',item.label,from,to]); view.dispatch({changes:{from,to,insert:'"PICK"'}}); }};
        const quoted={label:'"x"',...callbacks}, bare={label:'x',...callbacks};
        const elements=[{name:'item',completion:callbacks}], attributes=[{name:'mode',global:true,values:[quoted,quoted,bare,bare]}];
        const source=completeFromSchema(elements,attributes), support=xml({elements,attributes});
        const ext=host==='direct' ? support : [host==='markdown'?markdown({defaultCodeLanguage:xmlLanguage}):yamlFrontmatter({content:xmlLanguage}), xmlLanguage.data.of({autocomplete:source})];
        const prefix={direct:'',markdown:'intro\n```xml\n',frontmatter:'---\nk: intro\n---\n'}[host];
        const doc=prefix+'<item mode="x"/>'+(host==='markdown'?'\n```':'');
        let state=EditorState.create({doc,extensions:ext});
        const change = host==='direct' ? {from:0,to:0,insert:' '} : {from:doc.indexOf('intro'),to:doc.indexOf('intro')+5,insert:'longer'};
        state=state.update({changes:change}).state;
        const text=state.doc.toString(), pos=text.indexOf('x"/>')+1, tag=text.indexOf('<item')+3;
        const query=at=>{const [src]=state.languageDataAt('autocomplete',at,-1); return src(new CompletionContext(state,at,true))};
        const tagRow=query(tag).options[0];
        const {from,to,options}=query(pos); assert.equal(log.length,0);
        assert.equal(options[0],quoted); assert.equal(options[0],options[1]); assert.notEqual(options[2],bare); assert.notEqual(options[2],options[3]);
        const infos=[tagRow.info(tagRow),options[2].info(options[2])];
        options[0].apply({dispatch(spec){state=state.update(spec).state}},options[0],from,to);
        console.log(JSON.stringify({host,doc,change,tag,pos,from,to,infos,log,accepted:state.doc.toString()}));
    }
} finally { rmSync(dir,{recursive:true,force:true}); }
