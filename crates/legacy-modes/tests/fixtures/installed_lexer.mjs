// node installed_lexer.mjs <archive directory> <headless chromium>
import {driveBrowser} from '../../../parity-tests/host-probes/x11/browser-driver.mjs';
import {mkdtempSync, writeFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

function capture() {
    const units = s=>Array.from({length:s.length},(_,i)=>s.charCodeAt(i));
    const rows=[];
    for (const [name,parser] of [
        ['python', mkPython({operators:/^\p{Surrogate}/u,identifiers:/^[a-z]+|^./iu})],
        ['sticky', mkPython({operators:/^x/y})],
        ['sticky-chunk', mkPython({operators:/^x/y})],
        ['clike', clike({numberStart:/^\uD800$/,number:/^\p{Surrogate}/u,isIdentifierChar:/^[a-z]$/i,isPunctuationChar:/^\uDC00$/})],
        ['asn1', asn1({keywords:{Z:true}})],
        ['css', mkCSS({inline:true,propertyKeywords:{x:true}})],
        ['xml', mkXML({autoSelfClosers:{'x𐀀y':true}})],
        ['sql', sql({operatorChars:/^\p{Surrogate}$/u})],
        ['simple', simpleMode({start:[{regex:/\p{Surrogate}/u,push:'inside',indent:true,token:'atom'},{regex:/./u,token:'string'}],inside:[{regex:/Z/,pop:true,dedent:true,token:'number'},{regex:/./,token:'keyword'}]})],
        ['skip', simpleMode({start:[{regex:/a+/,token:'string'},{regex:/X/,push:'inside',token:'atom'},{regex:/./,token:'number'}],inside:[{regex:/Y/,pop:true,token:'keyword'},{regex:/./,token:'comment'}]})],
    ]) {
        const skip=name==='skip', sticky=name.startsWith('sticky'), chunk=name==='sticky-chunk';
        const prefix=skip?'a'.repeat(10001):chunk?' '.repeat(510):'';
        const tail=skip?'XY\nZ':chunk?'x\nx\n'+' '.repeat(28)+'\nx':sticky?'x\nx\nx':name==='xml'?'<x\ud800y>\n</x𐀀y>':name==='css'?'x:"\ud800";\ny:3;':'x\ud800y\nZ';
        const doc=prefix+tail, at=sticky?doc.length-1:skip?0:doc.indexOf('\ud800')+1;
        const removed=skip?'a':'', inserted=skip?'':sticky?'x':'\udc00';
        const view=new EditorView({parent:document.body,state:EditorState.create({doc,extensions:[StreamLanguage.define(parser),syntaxHighlighting(HighlightStyle.define([{tag:[tags.variableName,tags.operator,tags.string,tags.number,tags.atom,tags.keyword,tags.comment,tags.tagName,tags.propertyName,tags.angleBracket],class:'observed-token'}]))]})});
        const states=[];
        function spans(state) {
            const out=[];syntaxTree(state).iterate({enter(node){const tags=getStyleTags(node)?.tags;
                if(tags?.length)out.push([node.from,node.to,tags.map(t=>t.name)]);}}); return out;
        }
        const old=view.state, first=syntaxTree(old).children[0];
        function snapshot(){if(!forceParsing(view,view.state.doc.length,1000))throw Error('incomplete'); states.push(spans(view.state));}
        snapshot();
        if(!view.contentDOM.querySelector('.cm-line .observed-token'))throw Error(name+': missing installed highlighter');
        view.dispatch({changes:{from:at,to:at+removed.length,insert:inserted}});snapshot();
        view.dispatch({changes:{from:at,to:at+inserted.length,insert:removed}});snapshot();
        if(!skip && JSON.stringify(spans(old))!==JSON.stringify(states[0]))throw Error('old state changed');
        if(chunk && (first.length!==512 || syntaxTree(view.state).children[0]!==first))throw Error('expected reusable first chunk');
        rows.push({name,prefix:prefix && [prefix.charCodeAt(0),prefix.length],units:units(tail),at,removed:units(removed),inserted:units(inserted),states});view.destroy();
    }
    return rows;
}
const scratch=mkdtempSync(join(tmpdir(),'installed-legacy.'));
try {
    const {install,installed}=pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const root=dirname(install('@codemirror/legacy-modes').path);
    for(const name of ['@codemirror/language','@codemirror/state','@codemirror/view','@lezer/highlight'])install(name);
    const imports=Object.fromEntries([...installed].filter(([,p])=>p.url).map(([k,p])=>[k,p.url.href]));
    for(const name of ['simple-mode','python','clike','asn1','css','xml','sql'])imports[name]=pathToFileURL(join(root,'mode',name+'.js')).href;
    const html=join(scratch,'probe.html');
    writeFileSync(html,`<!doctype html><meta charset=utf-8><pre id=capture></pre><script type=importmap>${JSON.stringify({imports})}</script><script type=module src="capture.mjs"></script>`);
    writeFileSync(join(scratch,'capture.mjs'),`import {EditorState} from '@codemirror/state';
        import {EditorView} from '@codemirror/view';
        import {StreamLanguage,syntaxTree,syntaxHighlighting,HighlightStyle,forceParsing} from '@codemirror/language';
        import {getStyleTags,tags} from '@lezer/highlight';
        import {simpleMode} from 'simple-mode'; import {clike} from 'clike'; import {mkPython} from 'python';
        import {asn1} from 'asn1'; import {mkCSS} from 'css'; import {mkXML} from 'xml'; import {sql} from 'sql';
        const out=document.getElementById('capture');
        try {out.textContent=JSON.stringify((${capture})())} catch(e){out.textContent=e.stack}`);
    const result=await driveBrowser(resolve(process.argv[3]),['--headless','--disable-gpu','--disable-background-networking','--allow-file-access-from-files',`--user-data-dir=${join(scratch,'profile')}`],pathToFileURL(html).href, async()=>{});
    for(const row of JSON.parse(result))console.log(JSON.stringify(row));
} finally {rmSync(scratch,{recursive:true,force:true,maxRetries:10});}
