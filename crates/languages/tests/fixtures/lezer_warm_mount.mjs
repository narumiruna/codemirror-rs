// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chromium> @codemirror/lang-lezer,@codemirror/lang-yaml,@codemirror/lang-markdown crates/languages/tests/fixtures/lezer_warm_mount.mjs
import {lezer, lezerLanguage} from '@codemirror/lang-lezer';
import {markdown} from '@codemirror/lang-markdown';
import {yamlFrontmatter} from '@codemirror/lang-yaml';
import {Language, syntaxParserRunning, syntaxTree} from '@codemirror/language';
import {Compartment, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {IterMode, NodeProp} from '@lezer/common';

const check = (ok, msg) => { if (!ok) throw Error(msg); };
const template = '---\ntitle: 🦀\n---\n@top Main { "head" }\nPADGuard1 { x }\nOne { PAYLOAD y }\nPADGuard2 { z }\nTail { "tail" }\n';
const part = '@digit | ', repeat = 490;
const doc = template.replaceAll('PAD',' '.repeat(1100)).replace('PAYLOAD',part.repeat(repeat));
const encode = new TextEncoder();
function mount(state) {
    let body;
    syntaxTree(state).iterate({mode:IterMode.IgnoreMounts, enter(n) {
        if (n.name === 'Body') body = {origin:n.from, tree:n.tree.prop(NodeProp.mounted).tree};
    }});
    return body;
}
function capture(state) {
    const {origin,tree} = mount(state), bytes = [0];
    for (const c of state.doc.toString()) {
        if (c.length === 2) bytes.push(bytes.at(-1));
        bytes.push(bytes.at(-1) + encode.encode(c).length);
    }
    let depth = 0, count = 0, hash = 2166136261;
    tree.iterate({enter(n) {
        for (const word of [depth++, n.type.id, bytes[origin+n.from], bytes[origin+n.to]])
            hash = Math.imul(hash ^ word,16777619);
        count++;
    }, leave(){ depth--; }});
    return [bytes[origin], bytes[origin+tree.length], count, hash >>> 0];
}
function large(tree) {
    const bodies = tree.topNode.getChildren('RuleDeclaration').map(n => n.getChild('Body'));
    const [body] = bodies.filter(n => n.to-n.from>4096);
    check(body.tree, 'standalone Body tree'); return body.tree;
}

const now = Date.now, timeout = window.setTimeout, idle = window.requestIdleCallback;
let timer, ready;
// Run the real view worker. Deliver only its 100ms timer and idle callbacks
// by hand so that layout and machine load cannot change the capture.
Date.now = () => 1000;
window.setTimeout = (fn, wait, ...args) => {
    if (wait !== 100) return timeout.call(window, fn, wait, ...args);
    check(!timer, 'duplicate worker timer'); timer = () => fn(...args); return 1000000001;
};
window.requestIdleCallback = fn => { ready = fn; return 1000000002; };
const view = new EditorView({doc, extensions: yamlFrontmatter({content: lezer()}), parent:document.body});
try {
    const initialCoverage = view.state.field(Language.state).context.treeLen;
    const initialEnd = mount(view.state).tree.length + mount(view.state).origin;
    const initialTree = capture(view.state);
    const initialOuterEnd = syntaxTree(view.state).length;
    const wakes = [];
    while (syntaxParserRunning(view)) {
        check(wakes.length < 4 && timer, 'unexpected worker schedule');
        const deliver = timer; timer = null; deliver();
        const callback = ready; ready = null; callback({timeRemaining:() => 50});
        wakes.push(view.state.field(Language.state).context.treeLen);
    }
    check(wakes.at(-1) === doc.length, 'worker did not reach EOF');
    const before = capture(view.state);
    const steps = [];
    for (const replacements of [[['🦀','notes']], [['head','initial'],['tail','last']], [['One','Another']]]) {
        const state = view.state, old = mount(state), input = state.doc.toString();
        const changes = replacements.map(([find,insert]) => {
            const from = input.indexOf(find); check(from >= 0, find); return {from, to:from+find.length, insert};
        });
        view.dispatch({changes});
        check(view.state.field(Language.state).context.treeLen === view.state.doc.length, 'edit did not finish');
        const body = mount(view.state);
        steps.push({edits:changes.map(({from,to,insert})=>[encode.encode(input.slice(0,from)).length,encode.encode(input.slice(0,to)).length,insert]),
            tree:capture(view.state), sameMount:body.tree === old.tree, sharedBody:large(body.tree) === large(old.tree)});
    }
    // A syntax-only worker dispatch still passes through the transaction filter.
    const filterCalls = [];
    const filtered = new EditorView({doc, extensions:[yamlFrontmatter({content:lezer()}),
        EditorState.transactionFilter.of(tr => {
            if (tr.effects.some(e => e.is(Language.setState))) {
                filterCalls.push([tr.docChanged, tr.effects.length]);
                throw Error('reject syntax update');
            }
            return tr;
        })], parent:document.body});
    let rejectedTree;
    try {
        const deliver = timer; timer = null; deliver();
        const callback = ready; ready = null;
        let rejected = false;
        try { callback({timeRemaining:() => 50}); } catch (e) { rejected = e.message === 'reject syntax update'; }
        check(rejected, 'filter did not reject the worker dispatch');
        rejectedTree = capture(filtered.state);
    } finally { filtered.destroy(); }
    // A mounted token can cross the staged end of its outer Body token.
    const edgeTemplate = '---\nk: v\n---\nRule { /*PAD\nPAD*/ x }\n';
    const edge = new EditorView({doc:edgeTemplate.replaceAll('PAD','a'.repeat(3100)), extensions:yamlFrontmatter({content:lezer()}), parent:document.body});
    let edgeInitial, edgeFull;
    try {
        edgeInitial = capture(edge.state);
        const deliver = timer; timer = null; deliver();
        const callback = ready; ready = null; callback({timeRemaining:() => 50});
        edgeFull = capture(edge.state);
    } finally { edge.destroy(); }
    const fences = 'head\n\n> ```lezer\n> One {\n>   "🦀"\n> }\n> ```\n\n' + 'p'.repeat(180) + '\n\n```lezer\nTwo { One }\n```';
    const slot = new Compartment;
    const rules = inner => markdown({codeLanguages: name => name === 'lezer' ? inner : null});
    const md = new EditorView({doc:fences, extensions:slot.of(rules(lezerLanguage)), parent:document.body});
    const fenceEdits = [], fenceSteps = [];
    try {
        let old = [];
        function sample() {
            const next = [], captures = [];
            syntaxTree(md.state).iterate({mode:IterMode.IgnoreMounts, enter(n) {
                if (n.name !== 'FencedCode') return;
                const mount = n.tree.prop(NodeProp.mounted), ranges = mount.overlay.map(r => [n.from+r.from,n.from+r.to]);
                const origin = ranges[0][0], nodes = []; let d = 0;
                mount.tree.iterate({enter(c) { nodes.push([d++,c.type.id,origin+c.from,origin+c.to]); },leave(){d--;}});
                captures.push({shared:old.includes(mount.tree),ranges,nodes}); next.push(mount.tree);
            }});
            check(captures.length === 2, 'expected two Lezer overlays'); old = next; fenceSteps.push(captures);
        }
        sample();
        for (const [find,insert] of [['head','intro'],['One {','Grammar {']]) {
            const from = md.state.doc.toString().indexOf(find), to = from + find.length;
            fenceEdits.push([from,to,insert]); md.dispatch({changes:{from,to,insert}}); sample();
        }
        // Both segments map exactly, but neither can retain a different parser's tree.
        md.dispatch({effects:slot.reconfigure(rules(lezerLanguage.configure({}, 'replacement')))});
        sample();
    } finally { md.destroy(); }
    globalThis.nativeSupport = [JSON.stringify({template,part,repeat,initialCoverage,initialEnd,initialTree,initialOuterEnd,wakes,filterCalls,rejectedTree,edgeTemplate,edgeInitial,edgeFull,before,steps,fences,fenceEdits,fenceSteps})];
} finally {
    view.destroy(); Date.now = now; window.setTimeout = timeout; window.requestIdleCallback = idle;
}
