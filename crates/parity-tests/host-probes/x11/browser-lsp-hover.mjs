import {keymap, EditorView} from '@codemirror/view';
import {standardKeymap} from '@codemirror/commands';
import {hoverTooltips, LSPClient} from '@codemirror/lsp-client';
import {oneDark} from '@codemirror/theme-one-dark';

const uri = 'file:///probe.rs';
const pending = [], columns = [], traces = [];
let receive, sync;
const client = new LSPClient();
const reply = (id,result) => receive(JSON.stringify({jsonrpc:'2.0',id,result}));
await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
    const message = JSON.parse(raw);
    if (message.method === 'initialize') {
        queueMicrotask(() => reply(message.id,{capabilities:{hoverProvider:true,textDocumentSync:{openClose:true,change:2}}}));
    } else if (message.method === 'textDocument/didChange') {
        sync = message.params;
    } else if (message.method === 'textDocument/hover') {
        const {position,textDocument} = message.params;
        if (position.line !== 0 || textDocument.uri !== uri) throw Error('Wrong hover target');
        if (columns.length === 1 && sync?.contentChanges[0]?.text !== 'x🦀alpha') throw Error('Unsynced retry');
        pending.push(message.id);
        columns.push(position.character);
        report(columns.length === 1 ? 'wait' : 'retry');
    }
}}).initializing;
const style = EditorView.theme({'.cm-content':{fontFamily:'DejaVu Sans Mono',fontSize:'18px',paddingTop:'72px'}});
const view = new EditorView({doc:'🦀alpha',parent:document.body,extensions:[oneDark,style,keymap.of(standardKeymap),client.plugin(uri,'rust'),hoverTooltips({hoverTime:120})]});
view.focus();
const tooltip = () => view.dom.querySelector('.cm-lsp-hover-tooltip');
const bytes = text => new TextEncoder().encode(text).length;
function report(name) {
    const head = bytes(view.state.sliceDoc(0,view.state.selection.main.head));
    traces.push(`lsp=${name} text=${view.state.doc} head=${head} requests=[${columns}] hover=${tooltip()?.textContent ?? '-'} focused=${view.hasFocus}`);
}
view.dom.addEventListener('keydown', event => {
    const start = event.key === 'F2' ? 2 : event.key === 'F3' ? 3 : null;
    if (start === null) return;
    event.preventDefault();
    const id = pending.shift();
    if (id == null) throw Error('Missing request');
    reply(id,{range:{start:{line:0,character:start},end:{line:0,character:start+5}},contents:{kind:'plaintext',value:'alpha <literal>'}});
});
globalThis.lspHover = {
    report,
    count() { return columns.length; },
    text() { return view.state.doc.toString(); },
    hasTooltip() { return Boolean(tooltip()); },
    hit() {
        const rect = view.coordsAtPos(4);
        return {x:rect.left+.3,y:(rect.top+rect.bottom)/2};
    },
    sample() {
        const tip = tooltip();
        if (tip.children.length) throw Error('Plaintext content created an element');
        const color = getComputedStyle(tip.closest('.cm-tooltip')).backgroundColor.match(/\d+/g).slice(0,3)
            .map(value=>Number(value).toString(16).padStart(2,'0')).join('');
        traces.unshift(`paint=lsp-hover value=#${color}`);
    },
    finish() {
        if (pending.length || columns.length !== 2) throw Error('Unexpected hover traffic');
        const serialized = new TextEncoder().encode(traces.join('\n')+'\n');
        document.getElementById('capture').textContent = btoa(String.fromCharCode(...serialized));
    },
};
