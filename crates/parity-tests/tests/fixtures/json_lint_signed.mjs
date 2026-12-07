// Capture with capture_browser_fixture.mjs and @codemirror/lang-json,@codemirror/lang-markdown,@codemirror/lint.
import {jsonLanguage, jsonParseLinter} from '@codemirror/lang-json';
import {markdown} from '@codemirror/lang-markdown';
import {syntaxTree} from '@codemirror/language';
import {diagnosticCount, forEachDiagnostic, forceLinting, linter} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const source = jsonParseLinter(), captures = [];
for (const doc of ['?at line 1 column 0', '?at line 1 column 99', '?at line 2 column 1', '```json\n[123]\n```']) {
    const extensions=[linter(source,{delay:10000})], mounted=doc.startsWith('```');
    if(mounted)extensions.push(markdown({codeLanguages: () => jsonLanguage}));
    const view = new EditorView({doc, parent: document.body, extensions});
    if (mounted && syntaxTree(view.state).resolveInner(doc.indexOf('2')).name!=='Number') throw Error('expected JSON overlay');
    try {
        let result, failed = false;
        try { result = source(view).map(d => [d.from, d.to, d.severity, Array.from(d.message, c => c.charCodeAt(0))]); }
        catch (e) { if (!(e instanceof RangeError)) throw e; result = 'RangeError'; }
        try { forceLinting(view); }
        catch (e) { if (!(e instanceof RangeError)) throw e; failed = true; }
        await new Promise(resolve => setTimeout(resolve, 0));
        const visible = []; forEachDiagnostic(view.state, (_d,a,b) => visible.push([a,b]));
        captures.push(JSON.stringify({doc,mounted,result,failed,count:diagnosticCount(view.state),visible}));
    } finally { view.destroy(); }
}
globalThis.nativeSupport = captures;
