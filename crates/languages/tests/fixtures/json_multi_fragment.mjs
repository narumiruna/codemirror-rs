// node crates/languages/tests/fixtures/json_multi_fragment.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'json-multi-fragment-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const timers = new Map(); let timer = 0;
    Date.now = () => 1000;
    globalThis.setTimeout = fn => { timers.set(++timer, fn); return timer; };
    globalThis.clearTimeout = id => timers.delete(id);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState} = await load('@codemirror/state');
    const {Language, ParseContext, syntaxParserRunning, syntaxTree} = await load('@codemirror/language');
    const {TreeFragment} = await load('@lezer/common');
    const value = '"' + 'x'.repeat(1020) + '"';
    const gap = ' '.repeat(60);
    const doc = ('[0,' + gap + '0,{"v":' + value + '},0,' + gap + '2,' + gap + '0,[' + value + ',1],0,' + gap + '3,' + gap + '0,{"w":' + value + '},0').padEnd(7900) + ',0]';
    const edits = [1, doc.indexOf('2,'), doc.indexOf('3,')];
    const seedCut = 4600;
    const stop = (source, fragments, cutoff) => {
        const p = jsonLanguage.parser.startParse(source, fragments);
        p.stopAt(cutoff);
        let tree; while (!(tree = p.advance())) {}
        return tree;
    };
    const seed = stop(doc, [], seedCut);
    const containers = tree => {
        const n = tree.topNode.getChild('Array');
        return [...n.getChildren('Object'), ...n.getChildren('Array')].sort((a,b) => a.from-b.from);
    };
    const rows = tree => {
        let depth = 0; const out = [];
        tree.iterate({enter(n) { out.push([depth++, n.type.id, n.from, n.to]); }, leave() { depth--; }});
        return out;
    };
    const original = containers(seed);
    assert.equal(original.length, 3);
    assert(original.every(n => n.tree));
    const changes = edits.map((at,i) => ({fromA: at, toA: at+1, fromB: at+i, toB: at+i+2}));
    const fragments = TreeFragment.applyChanges(TreeFragment.addTree(seed, [], true), changes);
    const after = [...edits].reverse().reduce((s, at) => s.slice(0,at) + ' 1' + s.slice(at+1), doc);
    const cutoff = after.indexOf('{"w"');
    const warm = stop(after, fragments, cutoff);
    const identities = containers(warm).map((n,i) => n.tree === original[i].tree);
    assert.deepEqual(identities, [true,true,true]);
    const inside = cutoff + 500;
    const insideTree = stop(after, fragments, inside);
    assert.deepEqual(rows(insideTree), rows(warm));
    assert(containers(insideTree).every((n,i) => n.tree === original[i].tree));
    // Deliver the real stock view worker's scheduled callback; only the
    // synchronous edit slice is interrupted. The worker dispatches its effect.
    const work = ParseContext.prototype.work;
    const middle = after.indexOf('["') + 10;
    const changedIdentity = [true,false,true];
    for (const strict of [false,true]) for (const [successive,allow] of [[false,false],[true,false],[true,true]]) {
        const view = {state: EditorState.create({doc, extensions: [jsonLanguage.configure({strict}), EditorState.changeFilter.of(() => allow || [middle,middle+1])]}),
            hasFocus: true, viewport: {from:0,to:seedCut}, publications:0,
            plugin(def) { return this.worker ??= def.create(this); },
            dispatch(spec) {
                const tr = this.state.update(spec);
                if (tr.effects.some(e => e.is(Language.setState))) this.publications++;
                this.state = tr.state;
                this.worker.update({view:this, docChanged:tr.docChanged, selectionSet:!!tr.selection});
            }};
        const wake = () => {
            assert(syntaxParserRunning(view));
            assert.equal(timers.size, 1);
            const [[id,callback]] = timers; timers.delete(id); callback();
        };
        wake();
        const oldState = view.state, old = syntaxTree(oldState);
        assert.deepEqual(rows(old),rows(seed));
        const edit = at => ({from:at,to:at+1,insert:' 1'});
        try {
            ParseContext.prototype.work = function(until,target) {
                return work.call(this, typeof until === 'number' ? () => true : until, target);
            };
            if (successive) for (const at of [...edits].reverse()) view.dispatch({changes:edit(at)});
            else view.dispatch({changes: edits.map(edit)});
            const before = view.state;
            view.dispatch({changes:{from:middle,to:middle+1,insert:'y'}});
            assert.equal(view.state.doc.eq(before.doc), !allow);
            if (!allow) assert.equal(syntaxTree(view.state), syntaxTree(before));
        } finally { ParseContext.prototype.work = work; }
        const edited = view.state, prefix = syntaxTree(edited);
        view.viewport = {from:0,to:successive ? inside : cutoff};
        view.worker.update({view,docChanged:false,selectionSet:false});
        wake();
        assert.equal(view.publications,2);
        assert.equal(view.state.field(Language.state).context.treeLen, view.viewport.to);
        const actual = syntaxTree(view.state);
        assert.deepEqual(rows(actual),rows(warm));
        assert.deepEqual(containers(actual).map((n,i)=>n.tree === containers(old)[i].tree), allow ? changedIdentity : identities);
        assert.equal(syntaxTree(edited),prefix); assert.equal(syntaxTree(oldState),old);
        view.worker.destroy(); assert.equal(timers.size,0);
    }

    const fullSeed = jsonLanguage.parser.parse(doc);
    const tail = doc.length - 2;
    const all = [...changes, {fromA:tail,toA:tail+1,fromB:tail+3,toB:tail+4}];
    const fullAfter = after.slice(0,-2) + '1]';
    const full = jsonLanguage.parser.parse(fullAfter, TreeFragment.applyChanges(TreeFragment.addTree(fullSeed), all));
    assert(containers(full).every((n,i) => n.tree === containers(fullSeed)[i].tree));
    assert.deepEqual(rows(full), rows(jsonLanguage.parser.parse(fullAfter)));
    console.log(JSON.stringify({edits, middle, changedIdentity, seedCut, cutoff, inside, seed: rows(seed), warm: rows(warm), identities, full: rows(full)}));
} finally { rmSync(scratch, {recursive: true, force: true}); }
