// node go_body_edits.mjs <offline archive root> > go_body_edits.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'go-body-edits-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const goPackage = await load('@codemirror/lang-go');
    assert.deepEqual(Object.keys(goPackage).sort(), ['go', 'goLanguage', 'localCompletionSource', 'snippets']);
    const {go, goLanguage} = goPackage;
    const {NodeProp} = await load('@lezer/common');
    const {EditorState} = await load('@codemirror/state');
    const {forceParsing, getIndentation, foldable, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const ext = go();
    const open = doc => EditorState.create({doc, extensions:ext});
    function finish(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 10000));
        return view.state;
    }
    const template = `package demo
var head = 1
// 🦀
func First(arg int) {
  var outer = 1
  // After an edit on the previous line, this comment separates the next block from the fragment cut.
  if arg > 0 {
    var nested = 1
    // PAD
    use(nested)
  }
  use(outer)
}
var middle = 2
func Second() {
  // PAD
  var other = 3
  use(other)
}
var tail = 4
`;
    function blocks(tree) {
        const result = [];
        tree.iterate({enter(n) { if (n.name === 'Block') result.push(n.node.tree); }});
        assert.equal(result.length, 3);
        return result;
    }
    // Record the outer physical Trees retained by the second edit, including
    // anonymous repeat nodes that are absent from the public named cursor.
    function sharedRoots(before, after) {
        const old = new Set(), result = [];
        function remember(tree) {
            if (!tree.children) return;
            old.add(tree); for (const child of tree.children) remember(child);
        }
        function visit(tree, from) {
            if (!tree.children) return;
            if (old.has(tree)) result.push([tree.type.id, from, from + tree.length]);
            else tree.children.forEach((child,i)=>visit(child, from + tree.positions[i]));
        }
        remember(before); visit(after, 0); return result;
    }
    function physical(tree) {
        let hash = 2166136261, count = 0;
        const word = x => { hash = Math.imul(hash ^ x, 16777619); };
        function visit(t, from, depth) {
            count++;
            for (const x of [depth,t.children ? t.type.id : -1,from,from+t.length,
                t.children ? t.prop(NodeProp.lookAhead) ?? 0 : 0]) word(x);
            if (t.children) t.children.forEach((c,i)=>visit(c, from+t.positions[i], depth+1));
            else for (const x of t.buffer) word(x);
        }
        visit(tree,0,0);
        return [count,hash >>> 0];
    }
    function services(state) {
        const doc = state.doc.toString();
        return ['use(nested)', 'use(outer)', 'use(other)'].map((label,i) => {
            const at = doc.indexOf(label) + label.length - 1;
            const line = state.doc.lineAt(doc.indexOf('{', doc.indexOf(['if ', 'func First', 'func Second'][i])));
            const fold = foldable(state, line.from, line.to);
            const [fixed,local] = state.languageDataAt('autocomplete',at,-1);
            const ctx = new CompletionContext(state,at,true), result = local(ctx);
            return {at, indent:getIndentation(state, state.doc.lineAt(at).from), line:[line.from,line.to],
                fold:fold && [fold.from,fold.to], fixed:fixed(ctx)?.from,
                local:[result.from, result.options.map(o=>[o.label,o.type])]};
        });
    }
    function summary(tree) {
        let count = 0, errors = 0, hash = 2166136261, depth = 0;
        tree.iterate({enter(n) {
            for (const x of [depth++, n.type.id, n.from, n.to]) hash = Math.imul(hash ^ x,16777619);
            count++; if (n.type.isError) errors++;
        }, leave(){ depth--; }});
        return [count, errors, hash >>> 0];
    }
    Date.now = () => 1000;
    if (process.argv.includes('--large-repairs')) {
        for (const [line, repeats] of [
            ['var v = f(x.)\n', 1200], ['var v = f(x.)\n', 4800],
            ['var v = f(x.)\n', 9600], ['var x = 1\n', 12000],
        ]) {
            const tree = goLanguage.parser.parse('package p\n' + line.repeat(repeats));
            console.log(JSON.stringify([line, repeats, physical(tree)]));
        }
    } else for (const [name, pad, edits] of [
        ['shift',2600,[['head','renamedHead'],['tail','end']]],
        ['outer',2600,[['outer =','changed =']]],
        ['edge',2600,[['arg > 0','arg > 42']]],
        ['inner',2600,[['nested =','localName =']]],
        ['damaged',2600,[['middle = 2','middle = ']]],
        ['small',12,[['head','renamedHead']]],
    ]) {
        const source = template.replaceAll('PAD','x'.repeat(pad));
        const before = finish(open(source)), old = syntaxTree(before), oldBlocks = blocks(old);
        const beforeServices = services(before);
        const changes = edits.map(([from,insert])=>{
            const pos = source.indexOf(from); assert(pos >= 0);
            return {from:pos,to:pos+from.length,insert};
        });
        const warm = finish(before.update({changes}).state);
        const cold = finish(open(warm.doc.toString()));
        const warmTree = syntaxTree(warm), coldTree = syntaxTree(cold);
        const after = services(warm);
        assert.deepEqual(services(cold),after);
        // Go's reuse hook does not shift a closing brace. An intact, reused
        // IfStatement can therefore leave a different semicolon context.
        const strict = finish(EditorState.create({doc:source,extensions:goLanguage.configure({strict:true})}));
        let strictError = null;
        try { finish(strict.update({changes}).state); }
        catch (err) { const m = /^No parse at (\d+)$/.exec(err.message); if (!m) throw err; strictError = Number(m[1]); }
        assert.deepEqual(services(before),beforeServices);
        const shared = blocks(warmTree).map((b,i) => b != null && b === oldBlocks[i]);
        assert(blocks(coldTree).every((b,i) => !b || b !== oldBlocks[i]));
        const nextDoc = warm.doc.toString();
        const followAt = nextDoc.indexOf('package ')+8;
        const follow = {from:followAt,to:followAt+4,insert:'nextPackage'};
        const final = finish(warm.update({changes:follow}).state), finalTree = syntaxTree(final);
        const warmBlocks = blocks(warmTree);
        const finalShared = blocks(finalTree).map((b,i)=>b != null && b === warmBlocks[i]);
        console.log(JSON.stringify({name,template,pad,changes,before:summary(old),beforeServices,after,
            tree:summary(warmTree),cold:summary(coldTree),shared,strictError,follow,final:summary(finalTree),finalShared,finalServices:services(final),followReuse:sharedRoots(warmTree, finalTree),physical:[old,warmTree,finalTree].map(physical)}));
    }
} finally { rmSync(scratch,{recursive:true,force:true}); }
