// node template_mixed_workers.mjs target/cm-reference/archives > template_mixed_workers.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'template-mixed-workers-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline:true});
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree, syntaxTreeAvailable, ensureSyntaxTree, LanguageSupport} = await load('@codemirror/language');
    const {NodeProp, IterMode} = await load('@lezer/common');
    const {html} = await load('@codemirror/lang-html');
    const {typescriptLanguage: ts} = await load('@codemirror/lang-javascript');
    const base = html({nestedLanguages:[{tag:'script', attrs:a => a.probe === 'ts', parser:ts.parser}, {tag:'code',parser:ts.parser}],
        nestedAttributes:['data-ts','(click)','@click'].map(name=>({name,parser:ts.parser}))});
    Date.now = () => 1;
    function snapshot(tree, length) {
        const layers = [];
        function visit(tree, parent, at, overlay, anchor) {
            const rows = [], index = layers.length;
            const included = parent == null ? [[0,length]] : (overlay ?? [anchor]).flatMap(([lo,hi]) =>
                layers[parent].included.map(([a,b])=>[Math.max(lo,a),Math.min(hi,b)]).filter(([a,b])=>a<b));
            layers.push({parent, at, overlay, anchor, included, rows});
            tree.iterate({mode:IterMode.IgnoreMounts, enter(n) {
                rows.push([n.name,n.from,n.to]);
                const m = n.tree?.prop(NodeProp.mounted);
                if (m) visit(m.tree, index, at+n.from+(m.overlay?.[0]?.from || 0),
                    m.overlay?.map(r=>[at+n.from+r.from,at+n.from+r.to]) ?? null, [at+n.from,at+n.to]);
            }});
        }
        visit(tree,null,0,null,[0,tree.length]);
        return layers;
    }
    for (const kind of ['jinja','liquid','php','php-program','angular','vue']) {
        const name = kind.split('-')[0], outer = !['angular','vue'].includes(kind);
        const pkg = await load('@codemirror/lang-' + name);
        for (const mode of outer ? ['stock','html','js'] : ['stock','html']) {
            const configured = mode !== 'stock', jsBase = mode === 'js';
            const support = jsBase ? new LanguageSupport(ts) : base;
            const ext = pkg[name](name === 'php' ? {plain:kind === 'php-program', ...(configured && {baseLanguage:support.language})} : configured ? {base:support} : {});
            const gap = name === 'php' ? '<?= $x ?> ' : '{{x}}';
            const begin = kind === 'php-program' ? 'echo 1; ?> ' : outer ? gap : '';
            const attr = name === 'angular' ? '(click)="fire()"' : '@click="fire()"';
            const lead = configured ? '<code data-ts="g()">foo()</code>' : '<style>b{color:red}</style>';
            const host = lead + (outer ? (name === 'php' ? '<p>hi</b>' : '{% raw %}<i>hi</i>{% endraw %}') : `<widget/><p ${attr}>{{value}}</p>`);
            const script = configured ? '<script probe="ts">let a = fn<T>(0); ' : '<script>let a = 0; ';
            const before = jsBase ? `let a:number = 0; let s = 'a${gap}b'; ` : (!outer && !configured) ? host + `<p ${name === 'angular' ? '[prop]' : ':prop'}="` : host + script + (outer ? `let s = 'a${gap}b'; ` : '');
            const after = jsBase ? ' + 2; call(a);' : (!outer && !configured) ? ' + 2">{{ tail }}</p>' : ' + 2; call(a);</script>';
            const [open,close] = jsBase ? ['/*😀\n','*/'] : ['<!--😀\n','-->'];
            const prefix = begin + open + '.'.repeat(3000 - begin.length - open.length - close.length - before.length - 3) + close;
            const doc = prefix + before + 'mark' + after;
            const state = EditorState.create({doc,extensions:ext});
            assert(syntaxTreeAvailable(state,3000));
            assert(!syntaxTreeAvailable(state,3001));
            const initial = snapshot(syntaxTree(state),doc.length), from = doc.indexOf('mark');
            const lone = outer ? [doc.indexOf("'a"+gap)+1,doc.indexOf(gap+"b'")+gap.length] : [];
            let loneTree;
            if (lone.length) {
                assert(lone[0] > 0 && lone[1] > lone[0]);
                const exact = doc.slice(0,lone[0])+'\ud800'+doc.slice(lone[0]+1,lone[1])+'\udfff'+doc.slice(lone[1]+1);
                const tree = snapshot(syntaxTree(EditorState.create({doc:exact,extensions:ext})),exact.length);
                if (JSON.stringify(tree) !== JSON.stringify(initial)) loneTree = tree;
            }
            const changes = [{from,to:from+4,insert:'f(0)'}];
            if (mode === 'html') {
                const pos = doc.indexOf('"ts"')+1;
                changes.unshift({from:pos,to:pos+2,insert:'js'});
            }
            const edited = state.update({changes}).state;
            const stop = state.changes(changes).mapPos(3000, 1);
            assert(syntaxTreeAvailable(edited,stop));
            assert(!syntaxTreeAvailable(edited,stop+1));
            const changed = snapshot(syntaxTree(edited),edited.doc.length);
            const full = snapshot(ensureSyntaxTree(edited,edited.doc.length,10000),edited.doc.length);
            assert(initial.some(l => ['Script','SingleExpression'].includes(l.rows[0][0])));
            assert.notDeepEqual(changed,full);
            let strictError;
            if (mode === 'html') {
                const strictBase = html({nestedLanguages:[{tag:'script',parser:ts.configure({strict:true}).parser}]});
                const strict = pkg[name](name === 'php' ? {plain:kind === 'php-program',baseLanguage:strictBase.language} : {base:strictBase});
                const valid = EditorState.create({doc,extensions:strict});
                const pos = doc.indexOf('2; call');
                assert(pos > 3000);
                const bad = valid.update({changes:{from:pos,to:pos+1}}).state;
                assert(syntaxTreeAvailable(bad,3000));
                assert.throws(()=>ensureSyntaxTree(bad,bad.doc.length,10000), e=>{
                    strictError = Number(/at (\d+)/.exec(e.message)?.[1]);
                    return Number.isInteger(strictError) && strictError >= pos;
                });
            }
            const [head,tail] = doc.split(/\.{100,}/), pad = doc.length-head.length-tail.length;
            let edge;
            if (!jsBase) {
                // Put the last JS anchor exactly at the real initial viewport end.
                const last = initial.findLast(l=>['Script','SingleExpression'].includes(l.rows[0][0]));
                const extra = 3000 - last.anchor[0];
                assert(extra > 0);
                const shifted = head + '.'.repeat(pad+extra) + tail;
                const layers = snapshot(syntaxTree(EditorState.create({doc:shifted,extensions:ext})),shifted.length);
                assert(!layers.some(l=>l.anchor[0]>=3000));
                edge = {extra, layers:layers.map(l=>[l.rows[0][0],...l.anchor]).sort()};
            }
            console.log(JSON.stringify({kind,mode,head,pad,tail,changes,stop,initial,changed,full,lone,loneTree,strictError,edge}));
        }
    }
} finally { rmSync(root,{recursive:true,force:true}); }
