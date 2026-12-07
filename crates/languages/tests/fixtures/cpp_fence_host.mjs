// node cpp_fence_host.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'cpp-fence-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const pkg = await load('@codemirror/lang-cpp');
    assert.equal(pins.get('@codemirror/lang-cpp').version, '6.0.3');
    assert.equal(pins.get('@lezer/cpp').version, '1.1.6');
    assert.deepEqual(Object.keys(pkg), ['cpp','cppLanguage']);
    assert.notEqual(pkg.cpp(), pkg.cpp());
    assert.equal(pkg.cpp().language, pkg.cppLanguage);
    assert.deepEqual(pkg.cpp().support, []);
    const {EditorState} = await load('@codemirror/state');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {Language, ensureSyntaxTree, syntaxTree, getIndentation, foldable, matchBrackets} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    Date.now = () => 0;
    const line = 'template<class T> T f(T x){return x;} ';
    const doc = 'intro\n> ```cpp\n> ' + line.repeat(21) + '\n> /*one\n> two*/ ' + line.repeat(203) + '\n> ```\n';
    const state = EditorState.create({doc, extensions:markdown({codeLanguages:()=>pkg.cppLanguage})});
    function read(s, prior = new Map()) {
        let named = 2166136261, physical = named, objects = new Map(), segments;
        const shared = [];
        syntaxTree(s).iterate({mode:IterMode.IgnoreMounts, enter(n) {
            if (n.name !== 'FencedCode') return;
            const m = n.tree.prop(NodeProp.mounted);
            segments = m.overlay.map(r => [n.from+r.from, n.from+r.to]);
            const origin = segments[0][0];
            let depth = 0;
            m.tree.iterate({enter(c) {
                for (const x of [depth++, c.type.id, c.from+origin, c.to+origin, +!c.tree]) named = Math.imul(named^x,16777619);
            },leave(){depth--;}});
            function visit(o, pos, depth) {
                const i = objects.size;
                if (prior.has(o)) shared.push([i,prior.get(o)]);
                objects.set(o,i);
                for (const x of [depth,o.children ? o.type.id : -1,pos,o.length,...(o.buffer ?? [])]) physical = Math.imul(physical^x,16777619);
                o.children?.forEach((child,j) => visit(child,pos+o.positions[j],depth+1));
            }
            visit(m.tree,0,0);
        }});
        const data = at => s.languageDataAt('commentTokens',at).map(c=>c.line ?? null);
        const at = s.doc.toString().indexOf('{'), hit = matchBrackets(s,at,1);
        assert(hit.matched);
        const bounds = range => range && [range.from,range.to];
        const bracket = [bounds(hit.start),bounds(hit.end)];
        const indent = getIndentation(s,segments[2][0]);
        const open = s.doc.line(2), fold = bounds(foldable(s,open.from,open.to));
        return [{coverage:s.field(Language.state).context.treeLen,named:named>>>0,physical:physical>>>0,shared,segments,at,bracket,indent,fold,
            gapData:data(segments[0][1]+1),bodyData:data(segments[1][0]+2)},objects];
    }
    const [initial,a] = read(state);
    const edit = state.update({changes:{from:0,to:5,insert:'heading'}}).state;
    const [partial,b] = read(edit,a);
    assert(ensureSyntaxTree(edit,edit.doc.length,Infinity));
    const full = edit.update({}).state;
    const [eof,c] = read(full,b);
    const from = full.doc.toString().indexOf('two');
    const changed = full.update({changes:{from,to:from+3,insert:'four'}}).state;
    const [after] = read(changed,c);
    assert.deepEqual([initial,partial,eof].map(v=>v.coverage),[3000,3002,full.doc.length]);
    assert(after.shared.length>0);
    assert.deepEqual(read(state)[0],initial);
    console.log(JSON.stringify({lang:'cpp',host:'markdown',growing:false,doc,stages:[initial,partial,eof],from,after}));
} finally { rmSync(dir,{recursive:true,force:true}); }
