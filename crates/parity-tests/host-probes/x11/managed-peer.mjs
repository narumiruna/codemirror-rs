// Local stdio fixture. Never consult a project path or execute a server command.
import assert from 'node:assert/strict';

const uri='memory:overlay', range={start:{line:0,character:2},end:{line:0,character:4}};
const target='custom:/lib', location={uri:target,range:{start:{line:0,character:3},end:{line:0,character:9}}};
const expected=['initialize','initialized','textDocument/didOpen','textDocument/didOpen','textDocument/hover',
    'textDocument/hover','textDocument/signatureHelp','textDocument/completion','textDocument/didChange','textDocument/references','textDocument/definition','textDocument/didChange','textDocument/formatting','textDocument/didClose','textDocument/didOpen'];
let held;
function send(message) {
    const json=JSON.stringify({jsonrpc:'2.0',...message});
    process.stdout.write('Content-Length: '+Buffer.byteLength(json)+'\r\n\r\n'+json);
}
function receive({id,method,params}) {
    assert.equal(method,expected.shift());
    if (params?.textDocument && !['textDocument/didOpen','textDocument/didChange','textDocument/didClose'].includes(method)) assert.equal(params.textDocument.uri,uri);
    switch(method) {
    case 'initialize':return send({id,result:{capabilities:{textDocumentSync:2,referencesProvider:true,definitionProvider:true,hoverProvider:true,signatureHelpProvider:{},completionProvider:{}}}});
    case 'initialized':return;
    case 'textDocument/didClose':return assert.equal(params.textDocument.uri,target);
    case 'textDocument/didOpen':
        if (!expected.length) {
            assert.deepEqual(params.textDocument,{uri:target,version:2,text:'other',languageId:'text'});
            return send({method:'probe/reopened',params:{}});
        }
        return assert.deepEqual([params.textDocument.uri,params.textDocument.text],expected[0]==='textDocument/didOpen'?[uri,'🦀al']:[target,'go symbol']);
    case 'textDocument/hover':
        if (expected[0]==='textDocument/signatureHelp') {
            assert.deepEqual(params.position,{line:0,character:4});
            held=id;
            return send({method:'probe/hoverHeld',params:{}});
        }
        assert.deepEqual(params.position,{line:0,character:3});
        return send({id,result:{range,contents:['**Bold** `code`',{language:'local-python',value:'return x'}]}});
    case 'textDocument/signatureHelp':
        assert.ok(Number.isInteger(held));
        send({id:held,result:{contents:'must not appear'}});
        assert.deepEqual(params.position,{line:0,character:4});
        assert.equal(params.context.triggerKind,1);
        return send({id,result:{signatures:[{label:'alpha(x)',documentation:{kind:'plaintext',value:'<b>literal</b> **plain**'}}]}});
    case 'textDocument/completion':
        assert.deepEqual(params.position,{line:0,character:4});
        assert.equal(params.context.triggerKind,1);
        return send({id,result:['alpha','alpine'].map((label,i)=>({label,documentation:i?'preview <&>':{kind:'extension',value:'**Choice** `item`\n\n> - [x] done\n>   - [ ] later\n\n| name | link |\n| :--- | ---: |\n| a | https://cm.invalid/r |\n| long cell | [go](memory:go) |'},textEdit:{range,newText:label}}))});
    case 'textDocument/references':return send({id,result:[{...location,uri:'https://denied.invalid/'},location,{uri:target,range:{start:{line:0,character:0},end:{line:0,character:2}}}]});
    case 'textDocument/definition':return send({id,result:location});
    case 'textDocument/formatting':return send({id,error:{code:-32603,message:'<offline>'}});
    case 'textDocument/didChange':
        if(params.textDocument.uri===target) return assert.deepEqual(params.contentChanges,[{text:'++go symbol'}]);
        assert.deepEqual(params.contentChanges,[{text:'🦀alpine'}]);
        return send({method:'probe/synced',params:{}});
    }
}
let buf=Buffer.alloc(0);
for await(const chunk of process.stdin) {
    buf=Buffer.concat([buf,chunk]);
    while(true){
        assert.ok(buf.length<=65536);
        const sep=buf.indexOf('\r\n\r\n'); if(sep<0)break;
        const [,size]=/^Content-Length: (\d+)$/.exec(buf.subarray(0,sep).toString());
        const end=sep+4+Number(size); if(end>buf.length)break;
        receive(JSON.parse(buf.subarray(sep+4,end))); buf=buf.subarray(end);
    }
}
