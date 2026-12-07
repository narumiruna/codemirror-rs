// Mounted @codemirror/lsp-client 6.3.1 with an in-process peer. No URI I/O.
import {pythonLanguage} from '@codemirror/lang-python';
import {HighlightStyle, syntaxHighlighting} from '@codemirror/language';
import {tags} from '@lezer/highlight';
import {Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {startCompletion, closeCompletion, setSelectedCompletion} from '@codemirror/autocomplete';
import {Workspace, LSPClient, LSPPlugin, hoverTooltips, signatureHelp, showSignatureHelp,
    serverCompletion, jumpToDefinition, findReferences, formatDocument} from '@codemirror/lsp-client';

const source='memory:overlay', target='custom:/lib', tick=()=>new Promise(r=>setTimeout(r,10));
const location={uri:target,range:{start:{line:0,character:3},end:{line:0,character:9}}};
let receive;
const previews=[], displays=[];
function defer(queue, uri, answer) {
    return new Promise(resolve=>queue.push({uri, finish:()=>resolve(answer())}));
}
const other={uri:target,range:{start:{line:0,character:0},end:{line:0,character:2}}};
class Files extends Workspace {
    files=[];
    add(uri,doc,view) {
        const f={uri,doc,view,languageId:'text',version:0,getView(){return this.view;}};
        this.files.push(f);return f;
    }
    openFile(uri,language,view) {
        const f=this.getFile(uri);
        if(f) f.view=view;
        else this.client.didOpen(this.add(uri,view.state.doc,view));
    }
    closeFile(uri) {this.getFile(uri).view=null;}
    requestFile(uri) {
        const file=this.getFile(uri);
        return defer(previews,uri,()=>uri===target && this.getFile(uri)===file?file:null);
    }
    displayFile(uri) {
        const file=this.getFile(uri);
        return defer(displays,uri,()=>uri===target && file && this.getFile(uri)===file?this.mount(file):null);
    }
    mount(f) {return f.view??new EditorView({parent:document.body,doc:f.doc,extensions:this.client.plugin(f.uri,'text')});}
    syncFiles() {
        return this.files.flatMap(file=>{
            const plugin=file.view&&LSPPlugin.get(file.view),changes=plugin?.unsyncedChanges;
            if(!changes || changes.empty)return [];
            const prevDoc=file.doc;file.doc=file.view.state.doc;file.version++;plugin.clear();return [{file,prevDoc,changes}];
        });
    }
}
const choice='**Choice** `item`\n\n> - [x] done\n>   - [ ] later\n\n| name | link |\n| :--- | ---: |\n| a | https://cm.invalid/r |\n| long cell | [go](memory:go) |';
const review='<p><span class="local-review">Host</span> <strong><a href="memory:review">preview</a></strong></p>';
let linkHit, pickerReady=false;
const client=new LSPClient({workspace:c=>new Files(c),sanitizeHTML:html=>html==='preview &lt;&amp;>'?review:html,highlightLanguage:name=>name==='local-python'?pythonLanguage:null});
await client.connect({subscribe(fn){receive=fn;},unsubscribe(){},send(body){
    const {id,method}=JSON.parse(body),send=payload=>queueMicrotask(()=>receive(JSON.stringify({jsonrpc:'2.0',id,...payload})));
    switch(method){
        case 'initialize':send({result:{capabilities:{textDocumentSync:2,hoverProvider:true,referencesProvider:true,definitionProvider:true,completionProvider:{},signatureHelpProvider:{}}}});break;
        case 'textDocument/hover':send({result:{contents:['**Bold** `code`',{language:'local-python',value:'return x'}]}});break;
        case 'textDocument/signatureHelp':send({result:{signatures:[{label:'alpha(x)',documentation:{kind:'plaintext',value:'<b>literal</b> **plain**'}}]}});break;
        case 'textDocument/completion':send({result:[{label:'alpha',documentation:{kind:'extension',value:choice}},{label:'alpine',documentation:'preview <&>'}]});break;
        case 'textDocument/references':send({result:[{...location,uri:'https://denied.invalid/'},location,other]});break;
        case 'textDocument/definition':send({result:location});break;
        case 'textDocument/formatting':send({error:{code:-32603,message:'<offline>'}});break;
    }
}}).initializing;
const view=new EditorView({parent:document.body,doc:'🦀al',selection:{anchor:4},extensions:[syntaxHighlighting(HighlightStyle.define([{tag:tags.controlKeyword,color:'#256c31'}])),client.plugin(source,'text'),hoverTooltips({hoverTime:40}),signatureHelp(),serverCompletion(),EditorView.theme({'.cm-content':{paddingTop:'100px'},'.cm-lsp-documentation code':{backgroundColor:'#d4dced'},'.cm-lsp-completion-documentation .local-review':{color:'#783571'}})]});
const file=client.workspace.add(target,Text.of(['go symbol']),null);client.didOpen(file);
view.focus();
async function until(fn) {for(let i=0;i<150;i++){const v=fn();if(v)return v;await tick();}throw Error(`Timeout: ${fn}`);}
const node=selector=>until(()=>view.dom.querySelector(selector));
globalThis.managedContract={
    hit(){const r=view.coordsAtPos(3);return {x:r.left+.1,y:(r.top+r.bottom)/2};},
    async point(selector){
        await until(()=>pickerReady);
        const elt=await node('.cm-lsp-completion-documentation '+selector).catch(()=>{throw Error(`missing ${selector}, focus=${document.activeElement.className}, info=${view.dom.querySelector('.cm-lsp-completion-documentation')?.innerHTML}`)});
        await new Promise(requestAnimationFrame);
        const r=elt.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2;
        if(document.elementFromPoint(x,y)!==elt)throw Error('unhittable '+selector);
        return {x,y};
    },
    async run(){
        const rows=[];
        function rich(name,elt){const b=elt.querySelector('strong'),c=elt.querySelector('code');
            if(!c.getBoundingClientRect().width || getComputedStyle(b).fontWeight<600 || getComputedStyle(c).backgroundColor!=='rgb(212, 220, 237)')throw Error('Unpainted rich documentation');
            rows.push(`contract=${name} bold=${b.textContent} code=${c.textContent}`);}
        const hover=await node('.cm-lsp-hover-tooltip');rich('hover',hover);
        if(!Array.from(hover.querySelectorAll('span')).some(s=>s.textContent==='return' && getComputedStyle(s).color==='rgb(37, 108, 49)'))throw Error('no language highlight');
        showSignatureHelp(view);
        const sig=await node('.cm-lsp-signature-documentation');if(sig.children.length)throw Error('interpreted plaintext');
        rows.push(`contract=signature literal=${sig.textContent}`);
        startCompletion(view);rich('completion',await node('.cm-lsp-completion-documentation'));
        const info=await node('.cm-lsp-completion-documentation'),checks=[...info.querySelectorAll('blockquote li input')];
        if(!info.classList.contains('cm-lsp-documentation') || checks.length!==2 || !checks.every(c=>c.disabled) || !checks[1].closest('ul').parentElement.matches('li') || !hover.classList.contains('cm-lsp-documentation') || !sig.classList.contains('cm-lsp-documentation'))throw Error('structure/classes');
        const links=[...info.querySelectorAll('td a')];
        if(links.length!==2 || Math.abs(links[0].getBoundingClientRect().right-links[1].getBoundingClientRect().right)>1 || links[0].getBoundingClientRect().top>=links[1].getBoundingClientRect().top)throw Error('table grid');
        // The local host keeps the picker focused and observes links without navigating.
        view.dom.addEventListener('pointerdown',e=>{if(e.target.closest('.cm-lsp-completion-documentation'))e.preventDefault();},true);
        view.dom.addEventListener('click',e=>{const a=e.target.closest('a');if(a){e.preventDefault();linkHit=a.getAttribute('href');}},true);
        pickerReady=true;
        await until(()=>linkHit===links[0].getAttribute('href'));
        rows.push(`contract=table hit=${linkHit} tasks=${checks.map(c=>c.checked)} head=${view.state.selection.main.head}`);
        view.dispatch({effects:setSelectedCompletion(1)});
        const reviewed=await until(()=>{const elt=view.dom.querySelector('.cm-lsp-completion-documentation');return elt?.textContent==='Host preview' && elt;});
        if(!reviewed.querySelector('strong > a') || getComputedStyle(reviewed.querySelector('.local-review')).color!=='rgb(120, 53, 113)')throw Error('lost host markup');
        rows.push(`contract=review text=${reviewed.textContent}`);
        await until(()=>linkHit==='memory:review');rows.push(`contract=review-hit target=${linkHit}`);closeCompletion(view);
        findReferences(view);await until(()=>previews.length===3);
        previews[2].finish();await tick();previews[1].finish();await tick();
        rows.push(`contract=await-preview calls=${previews.length} rows=${view.dom.querySelectorAll('.cm-lsp-reference').length}`);
        previews[0].finish(); // denied, last to settle
        const row=await node('.cm-lsp-reference'),strong=row.querySelector('strong');
        const prefix=view.dom.querySelector('.cm-lsp-reference-file').textContent+':'+row.firstChild.textContent.trimStart();
        rows.push(`contract=preview rows=${view.dom.querySelectorAll('.cm-lsp-reference').length} text=${prefix}${strong.previousSibling.textContent}|${strong.textContent}|${strong.nextSibling?.textContent??''} hidden=${!file.view} order=${Array.from(view.dom.querySelectorAll('.cm-lsp-reference strong'),s=>s.textContent).join(',')}`);
        row.click();await until(()=>displays.length===1);
        jumpToDefinition(view);await until(()=>displays.length===2);
        rows.push(`contract=await-display calls=${displays.length} hidden=${!file.view}`);
        displays[1].finish();await until(()=>file.view?.state.selection.main.head===3);
        rows.push(`contract=jump head=${file.view.state.selection.main.head}`);
        file.view.dispatch({changes:{from:0,insert:'++'}});client.sync();file.view.destroy();client.workspace.mount(file);
        displays[0].finish();await until(()=>file.view.state.selection.main.head===5);
        rows.push(`contract=replace head=${file.view.state.selection.main.head} text=${file.view.state.doc}`);
        formatDocument(view);const dialog=await node('.cm-lsp-message-error');
        rows.push(`contract=error label=${dialog.querySelector('form').firstChild.textContent}`);
        row.click();await until(()=>displays.length===3);
        file.view.destroy();client.workspace.files=client.workspace.files.filter(f=>f!==file);client.didClose(target);
        const replacement=client.workspace.add(target,Text.of(['other']),null);
        replacement.version=file.version+1;client.didOpen(replacement);client.workspace.mount(replacement);
        displays[2].finish();await tick();
        rows.push(`contract=reopen head=${replacement.view.state.selection.main.head} text=${replacement.view.state.doc}`);
        globalThis.nativeSupport=rows;
        finish();
    }
};
let finish;await new Promise(r=>{finish=r;});
