// Run with capture_browser_fixture.mjs, verified local archives and Chromium.
import * as lsp from '@codemirror/lsp-client';
import {EditorState, Prec} from '@codemirror/state';
import {EditorView, keymap} from '@codemirror/view';
import {startCompletion, currentCompletions} from '@codemirror/autocomplete';

const tick = ms => new Promise(done => setTimeout(done, ms));
const nameOf = fn => Object.keys(lsp).find(name => lsp[name] === fn);
const describe = groups => groups.flat().filter(b => nameOf(b.run) || b.key === 'sentinel')
    .map(b => [b.key, nameOf(b.run) ?? 'sentinel', !!b.preventDefault]);
const sentinel = keymap.of([{key: 'sentinel', run: () => false}]);
const measured = {exports: Object.keys(lsp), keymaps: {}, bundles: {}, completion: {}};
for (const name of Object.keys(lsp).filter(k => k.endsWith('Keymap'))) measured.keymaps[name] = describe(lsp[name]);
// Exercise the built-in workspace, not a subclass that chooses a policy.
{
    const client = new lsp.LSPClient(), uri = 'memory:single';
    const main = new EditorView({parent: document.body, extensions: client.plugin(uri, 'text')});
    const other = new EditorView({parent: document.body});
    const ws = client.workspace, file = await ws.requestFile(uri);
    let duplicateRejected = false;
    try { ws.openFile(uri, 'text', other); } catch (err) {
        if (!String(err).includes("doesn't support multiple views")) throw err;
        duplicateRejected = true;
    }
    measured.workspace = {duplicateRejected, count: ws.files.length, original: file.getView(other) === main,
        displayOriginal: await ws.displayFile(uri) === main, missingFile: await ws.requestFile('memory:missing') === null,
        missingDisplay: await ws.displayFile('memory:missing') === null};
    other.destroy(); main.destroy();
}
for (const mode of ['current', 'legacy']) {
    const client = new lsp.LSPClient({extensions: mode === 'current' ? lsp.languageServerExtensions() : []});
    const uri = 'memory:stock';
    const ext = mode === 'current' ? client.plugin(uri, 'text') : lsp.languageServerSupport(client, uri, 'text');
    const view = new EditorView({parent: document.body, doc: 'ab', extensions: [sentinel, ext]});
    let caps, receive;
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const m = JSON.parse(raw);
        if (m.method === 'initialize') {
            caps = m.params.capabilities;
            queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id: m.id, result: {capabilities: {}}})));
        }
    }}).initializing;
    const target = {line: 0, character: 0};
    receive(JSON.stringify({jsonrpc: '2.0', method: 'textDocument/publishDiagnostics',
        params: {uri, diagnostics: [{message: 'stock', range: {start: target, end: target}}]}}));
    const {diagnosticCount} = await import('@codemirror/lint');
    measured.bundles[mode] = {keys: describe(view.state.facet(keymap)), diagnostics: diagnosticCount(view.state),
        diagnosticCapability: !!caps.textDocument.publishDiagnostics};
    view.destroy(); client.disconnect();
}
measured.noSignatureKeys = describe(EditorState.create({extensions: [lsp.signatureHelp({keymap: false}), sentinel]}).facet(keymap));
for (const override of [false, true]) {
    const client = new lsp.LSPClient();
    let receive, localCalls = 0, serverCalls = 0;
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const m = JSON.parse(raw), reply = result => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id: m.id, result})));
        if (m.method === 'initialize') reply({capabilities: {completionProvider: {}}});
        if (m.method === 'textDocument/completion') { serverCalls++; reply([{label: 'remote'}]); }
    }}).initializing;
    const local = () => { localCalls++; return {from: 0, options: [{label: 'local'}]}; };
    const view = new EditorView({parent: document.body, extensions: [client.plugin('memory:stock', 'text'),
        Prec.high(EditorState.languageData.of(() => [{autocomplete: local}])), lsp.serverCompletion({override})]});
    view.focus(); startCompletion(view);
    for (let i = 0; i < 50 && !currentCompletions(view.state).some(c => c.label === 'remote'); i++) await tick(10);
    const sources = view.state.languageDataAt('autocomplete', 0);
    measured.completion[String(override)] = {localCalls, serverCalls, positional: sources.map(s => s === local ? 'local' : s === lsp.serverCompletionSource ? 'remote' : 'other'), labels: currentCompletions(view.state).map(c => c.label)};
    if (serverCalls !== 1) throw Error(`missing server request: ${override}`);
    view.destroy(); client.disconnect();
}
// Exercise commands as public functions as well as observing their key bindings.
{
    const uri = 'memory:commands', client = new lsp.LSPClient({extensions: [lsp.serverDiagnostics()]});
    const view = new EditorView({parent: document.body, doc: 'word here', extensions: [client.plugin(uri, 'text'), lsp.signatureHelp()]});
    const log = [], at = n => ({line: 0, character: n});
    const loc = n => ({uri, range: {start: at(n), end: at(n + 1)}});
    const jumps = ['definition', 'declaration', 'implementation', 'typeDefinition'];
    let receive;
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(body) {
        const m = JSON.parse(body), method = m.method.replace('textDocument/', '');
        if (m.id == null) return;
        let result = null;
        if (method === 'initialize') result = {capabilities: {referencesProvider:true, renameProvider:true,
            signatureHelpProvider:{}, ...Object.fromEntries(jumps.map(j => [j + 'Provider', true]))}};
        else {
            log.push(method);
            if (jumps.includes(method)) result = [loc(jumps.indexOf(method) + 1), loc(0)];
            if (method === 'signatureHelp') result = {signatures: [{label:'a'}, {label:'b'}]};
            if (method === 'references') result = [loc(0)];
            if (method === 'rename' && m.params.newName !== 'fresh') throw Error('rename value');
        }
        queueMicrotask(() => receive(JSON.stringify({jsonrpc:'2.0', id:m.id, result})));
    }}).initializing;
    async function until(f) { for(let i=0;i<40;i++){if(f())return; await tick(5);} throw Error(String(f)); }
    const check = (name) => {if(!lsp[name](view)) throw Error('declined ' + name);};
    const mapping = client.workspaceMapping();
    if (!(mapping instanceof lsp.WorkspaceMapping) || !(client.workspace instanceof lsp.Workspace) || !lsp.LSPPlugin.get(view)) throw Error('workspace/plugin');
    view.dispatch({changes:{from:0,insert:'x'}});
    const mapped = mapping.mapPosition(uri, at(1)); mapping.destroy();
    const heads = [];
    for (const [index, name] of ['jumpToDefinition','jumpToDeclaration','jumpToImplementation','jumpToTypeDefinition'].entries()) {
        check(name); await until(() => view.state.selection.main.head === index + 1); heads.push(view.state.selection.main.head);
    }
    check('formatDocument'); await until(() => log.includes('formatting'));
    check('renameSymbol'); const form = view.dom.querySelector('.cm-lsp-rename-panel form');
    form.elements.namedItem('name').value='fresh'; form.requestSubmit(); await until(() => log.includes('rename'));
    check('findReferences'); await until(() => view.dom.querySelector('.cm-lsp-reference'));
    const close = [lsp.closeReferencePanel(view), lsp.closeReferencePanel(view)];
    view.focus(); check('showSignatureHelp'); const labels=[];
    for(const [name, label] of [[null,'a'],['nextSignature','b'],['nextSignature','b'],['prevSignature','a'],['prevSignature','a']]) {
        if(name)check(name); await until(()=>view.dom.querySelector('.cm-lsp-signature')?.textContent===label); labels.push(label);
    }
    measured.commands = {log, mapped, heads, close, labels};
    view.destroy(); client.disconnect();
}
globalThis.nativeSupport = [JSON.stringify(measured)];
