// capture_browser_fixture.mjs <archives> <chromium> @codemirror/lang-lezer,@codemirror/lang-yaml,@codemirror/lang-markdown <this file>
import {lezer, lezerLanguage} from '@codemirror/lang-lezer';
import {yamlFrontmatter} from '@codemirror/lang-yaml';
import {markdown} from '@codemirror/lang-markdown';
import {EditorView} from '@codemirror/view';
import {Language, syntaxTree, syntaxParserRunning} from '@codemirror/language';
import {IterMode, NodeProp} from '@lezer/common';
import {highlightTree, tagHighlighter, tags} from '@lezer/highlight';

let timer, ready;
const timeout = window.setTimeout;
window.setTimeout = (fn, wait, ...args) => {
    if (wait !== 100) return timeout.call(window, fn, wait, ...args);
    timer = () => fn(...args); return 1000000001;
};
window.requestIdleCallback = fn => {ready = fn; return 1000000002;};
Date.now = () => 1000;
function sample(view, at, inside) {
    const s = view.state, tree = syntaxTree(s), mounts = [];
    tree.iterate({mode:IterMode.IgnoreMounts, enter(n) {
        const m = n.tree?.prop(NodeProp.mounted);
        if (m) mounts.push([n.name,n.from,n.to,m.tree.length]);
    }});
    const service = pos => {
        let variable = false;
        highlightTree(tree, tagHighlighter([{tag:tags.variableName, class:'variable'}]),
            () => { variable = true; }, pos - 1, pos);
        return [s.languageDataAt('commentTokens',pos,-1)[0]?.line === '//', variable];
    };
    return {coverage:s.field(Language.state).context.treeLen, outer:tree.length, mounts,
        services:(inside == null ? [at] : [inside,at]).map(service),
        leaf:tree.resolveInner(at,-1).name, active:lezerLanguage.isActiveAt(s, at,-1),
        ...(inside == null ? {} : {inside:[tree.resolveInner(inside,-1).name,lezerLanguage.isActiveAt(s,inside,-1)]})};
}
const cases = [
    ['header', '---\ntitle: '+ 'a'.repeat(3600) + '\n---\nA { a }\n', yamlFrontmatter({content:lezer()}), 12, 'xy', 'A { a'],
    ['fence', '```lezer\n'+'R { x }\n'.repeat(700)+'```\n\n```lezer\nS { x }\n```', markdown({codeLanguages:()=>lezerLanguage}), 9, 'New', 'S { x'],
];
const result = {};
for (const [name, doc, extension, pos, insert, marker] of cases) {
    const view = new EditorView({doc,extensions:extension,parent:document.body});
    const read = () => sample(view, view.state.doc.toString().indexOf(marker)+marker.length, name === 'fence' ? view.state.doc.toString().lastIndexOf('R { x')+5 : null);
    try {
        const initial = read();
        view.dispatch({changes:{from:pos,to:pos+1,insert}});
        const edited = read(), wakes = [];
        while(syntaxParserRunning(view)) {
            if (!timer || wakes.length >= 4) throw Error('bad schedule');
            const deliver = timer; timer = null; deliver();
            const idle = ready; ready = null; idle({timeRemaining:()=>50}); wakes.push(read());
        }
        result[name] = {initial,edited,wakes};
    } finally {view.destroy(); timer = ready = null;}
}
globalThis.nativeSupport = [JSON.stringify(result)];
