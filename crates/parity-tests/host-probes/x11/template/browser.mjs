// Real EditorView, browser timers and requestIdleCallback. Do not force the parser.
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {syntaxTree, syntaxTreeAvailable} from '@codemirror/language';
import {IterMode, NodeProp, Tree} from '@lezer/common';
import {angular} from '@codemirror/lang-angular';
import {vue} from '@codemirror/lang-vue';
import {jinja} from '@codemirror/lang-jinja';
import {liquid} from '@codemirror/lang-liquid';
import {php} from '@codemirror/lang-php';

function scripts(tree, result = []) {
    tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
        const mount = node.tree?.prop(NodeProp.mounted);
        if (mount) {
            if (mount.tree.type.name === 'Script') result.push(mount.tree);
            scripts(mount.tree, result);
        }
    }});
    return result;
}
function objects(tree, out = new Set()) {
    for (const child of tree.children) if (child instanceof Tree) {
        out.add(child);
        objects(child, out);
    }
    return out;
}
async function settle(view) {
    const end = performance.now() + 8000;
    while (!syntaxTreeAvailable(view.state, view.state.doc.length)) {
        if (performance.now() > end) throw Error('worker did not publish');
        await new Promise(resolve => setTimeout(resolve, 20));
    }
    // Availability can include private work. Wait for the public second script.
    while (scripts(syntaxTree(view.state)).length < 2) {
        if (performance.now() > end) throw Error('missing second script');
        await new Promise(resolve => setTimeout(resolve, 20));
    }
}
const rows = [];
for (const [kind, support, header] of [
    ['angular', angular, '[prop]="p"'], ['vue', vue, 'v-bind:p="p"'],
    ['jinja', jinja, '{{ x }}'], ['liquid', liquid, '{{ x }}'], ['php', php, '<?= $x ?>'],
]) {
    const attr = ['angular','vue'].includes(kind);
    const lead = '<!--' + '.'.repeat(3110) + '-->\n';
    const doc = lead + (attr ? `<p ${header}></p>` : header) + '<main><script>' +
        'function f(){return 1234;}\n'.repeat(200) + 'let tail=2;</script>' +
        '<b>' + 'g'.repeat(160) + '</b><script>let stable=7;</script><i>right</i></main>';
    const view = new EditorView({state:EditorState.create({doc, extensions:support()}),parent:document.body});
    try {
        const probe = doc.indexOf('stable') + 1;
        const data = state => state.languageDataAt('commentTokens',probe)[0]?.line === '//';
        const early = data(view.state), initial = view.state;
        await settle(view);
        const before = scripts(syntaxTree(view.state)).slice(-2);
        const from = doc.indexOf('tail=2')+5;
        const changes = [{from, to:from+1, insert:'3'}];
        if (attr) {
            const at = doc.indexOf(header) + (kind === 'angular' ? 5 : 6);
            changes.unshift({from:at, to:at+1, insert:kind === 'angular' ? ' ' : ':'});
        }
        const parsed = data(view.state);
        view.dispatch({changes});
        await settle(view);
        const after = scripts(syntaxTree(view.state)).slice(-2), priorObjects = objects(before[0]);
        rows.push(JSON.stringify({kind, early, parsed, edited:data(view.state), retained:data(initial),
            replaced:before[0] !== after[0], inside:[...objects(after[0])].some(o => priorObjects.has(o)), stable:before[1] === after[1]}));
    } finally { view.destroy(); }
}
globalThis.nativeSupport = rows;
