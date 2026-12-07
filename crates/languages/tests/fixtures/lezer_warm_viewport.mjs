// node lezer_warm_viewport.mjs <offline archive root> > lezer_warm_viewport.json
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'lezer-warm-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const {lezer, lezerLanguage} = await load('@codemirror/lang-lezer');
    const {DocInput, Language, ensureSyntaxTree, syntaxParserRunning, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const timers = new Map();
    let ticket = 0;
    globalThis.setTimeout = f => (timers.set(++ticket, f), ticket);
    globalThis.clearTimeout = id => timers.delete(id);
    Date.now = () => 1000;
    const part = 'Item | ', repeats = 370, comment = '// ' + 'c'.repeat(88) + '\n';
    const head = '@top Main { Item }\nOne { ' + part.repeat(repeats) + 'Item }\n';
    const doc = head + comment.repeat(44) + 'Tail { "🦀" }';
    const state = EditorState.create({doc, extensions: lezer()});
    const view = {state, viewport:{from:0, to:3400}, hasFocus:true,
        plugin(def) { return this.worker ??= def.create(this); },
        dispatch(spec) {
            const tr = this.state.update(spec);
            this.state = tr.state;
            this.worker.update({view:this, docChanged:tr.docChanged, selectionSet:!!tr.selection});
        }};
    function sample(state) {
        const tree = syntaxTree(state);
        let depth = 0, count = 0, hash = 2166136261;
        tree.iterate({enter(n) {
            for (const x of [depth++, n.type.id, n.from, n.to]) hash = Math.imul(hash ^ x, 16777619);
            count++;
        }, leave(){ depth--; }});
        return [state.field(Language.state).context.treeLen, tree.length, count, hash >>> 0];
    }
    function wake() {
        assert.equal(timers.size, 1);
        const [[id, f]] = timers;
        timers.delete(id); f();
    }
    assert(syntaxParserRunning(view));
    const initial = sample(state);
    const editAt = doc.indexOf('Tail');
    const changes = {from:editAt, to:editAt+4, insert:'LastRule'};
    const initialEdit = sample(state.update({changes}).state);
    const inComment = initial[0] + 1;
    const commentEdit = sample(state.update({changes:{from:inComment,to:inComment+4,insert:'LastRule'}}).state);
    const shift = '// shifted\n';
    const shifted = sample(state.update({changes:{from:0, insert:shift}}).state);
    // The JS worker puts newly reported geometry in the parse context before
    // it spends any idle rounds. This also affects synchronous Apply work.
    function report(to) {
        view.viewport = {from:0,to};
        view.worker.update({view, docChanged:false, selectionSet:false});
    }
    report(3800);
    const scrollEdit = sample(state.update({changes}).state);
    assert.equal(scrollEdit[0],3800);
    report(3400);
    wake();
    const visible = sample(view.state);
    const visibleEdit = sample(view.state.update({changes}).state);
    wake();
    const full = sample(view.state);
    assert(!syntaxParserRunning(view));
    const headEdit = sample(view.state.update({changes:{from:5,to:9,insert:'LastRule'}}).state);
    const oldTree = syntaxTree(view.state), oldDoc = view.state.doc;
    view.dispatch({changes});
    const edited = sample(view.state);
    const body = t => t.resolve(head.indexOf('{', head.indexOf('One')) + 1,-1).parent.tree;
    assert(body(oldTree));
    const sharedBody = body(oldTree) === body(syntaxTree(view.state));
    assert(sharedBody);
    const cold = lezerLanguage.parser.parse(new DocInput(view.state.doc));
    assert.equal(cold.toString(), syntaxTree(view.state).toString());
    assert.equal(oldDoc.toString(), doc);
    assert(!syntaxParserRunning(view));
    view.worker.destroy();
    const strict = EditorState.create({doc, extensions:lezerLanguage.configure({strict:true})});
    assert(ensureSyntaxTree(strict,doc.length,1000));
    const complete = strict.update({}).state;
    assert.equal(syntaxTree(complete).length, doc.length);
    assert.throws(() => syntaxTree(complete.update({changes:{from:editAt,insert:'!'}}).state),
        {name:'SyntaxError', message:`No parse at ${editAt}`});
    console.log(JSON.stringify({part, repeats, comment, initial, initialEdit, commentEdit, headEdit, shift, shifted, scrollEdit, visible, visibleEdit, full, editAt, edited, sharedBody, strictError:editAt}));
} finally { rmSync(scratch,{recursive:true, force:true}); }
