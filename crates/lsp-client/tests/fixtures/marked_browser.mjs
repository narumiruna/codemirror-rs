// Write a self-contained mounted oracle for capture_browser_fixture.mjs.
import {readFileSync} from 'node:fs';
const rows = readFileSync(new URL('./marked_matrix.jsonl', import.meta.url), 'utf8').trimEnd().split('\n').map(JSON.parse);
console.log(`import {EditorView} from '@codemirror/view';
import {LSPClient, LSPPlugin} from '@codemirror/lsp-client';
const tags=[]; let fragment, count=0, sanitizers=0;
const client=new LSPClient({highlightLanguage(tag){tags.push(tag ?? null);return null;},
    sanitizeHTML(html){fragment=html;sanitizers++;return 'local result';}});
const view=new EditorView({parent:document.body,extensions:client.plugin('memory:matrix')});
const plugin=LSPPlugin.get(view);
for(const {name,input,html,calls} of ${JSON.stringify(rows)}) {
    if(plugin.docToHTML(input,'markdown')!=='local result'||fragment!==html||sanitizers!==1||
       JSON.stringify(tags)!==JSON.stringify(calls.map(c=>c[0]))) throw Error(name);
    count++;tags.length=0;sanitizers=0;fragment=null;
}
view.destroy();globalThis.nativeSupport=['stock matrix: '+count];`);
