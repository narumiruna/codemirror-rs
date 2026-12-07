// node hosted_lr_workers.mjs <local archive root> > hosted_lr_workers.jsonl
// Run the pinned language packages and their real view worker with an untimed
// host. Capture visible-first and EOF publication, then EOF after an append.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'hosted-lr-workers-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const timers = new Map();
    let next = 0;
    Date.now = () => 1000;
    globalThis.setTimeout = fn => { timers.set(++next, fn); return next; };
    globalThis.clearTimeout = key => timers.delete(key);
    const {EditorState} = await load('@codemirror/state');
    const {Language, syntaxTree, syntaxParserRunning} = await load('@codemirror/language');
    for (const [name, head, part, tail] of [
        ['cpp', '', 'int x;\n', ''], ['css', '', '.x{color:red;}\n', ''],
        ['go', 'package p\n', 'var x = 1\n', ''], ['java', 'class C {\n', 'int x;\n', '}'],
        ['json', '[', '0,', '0]'], ['less', '', '.x{color:red;}\n', ''],
        ['lezer', '', 'A { "x" }\n', ''], ['rust', '', 'const X:i32=0;\n', ''],
        ['sass', '', '.x{color:red;}\n', ''], ['wast', '', '(module)\n', ''],
        ['xml', '<r>', '<x/>\n', '</r>'], ['yaml', '[', '0, ', '0]\n'],
    ]) {
        const language = (await load('@codemirror/lang-' + name))[name + 'Language'];
        const repeats = Math.ceil(5000 / part.length);
        const state = EditorState.create({doc: head + part.repeat(repeats) + tail, extensions: [language]});
        const view = {state, hasFocus: true, viewport: {from:0, to:3400},
            plugin(def) { return this.worker ??= def.create(this); },
            dispatch(spec) {
                const tr = this.state.update(spec);
                this.state = tr.state;
                this.worker.update({view:this, docChanged:tr.docChanged, selectionSet:!!tr.selection});
            }};
        function wake() {
            assert.equal(timers.size, 1);
            const [[id, fn]] = timers;
            timers.delete(id);
            fn();
        }
        function snapshot(current = view.state) {
            let hash = 2166136261, count = 0, depth = 0;
            syntaxTree(current).iterate({enter(n) {
                for (const word of [depth++, n.type.id, n.from, n.to]) hash = Math.imul(hash ^ word, 16777619);
                count++;
            }, leave() { depth--; }});
            return [current.field(Language.state).context.treeLen, count, hash >>> 0];
        }
        assert(syntaxParserRunning(view));
        // Report geometry to the installed worker but do not run the first
        // wake. Apply must map that viewport, not parse the entire new tail.
        view.worker.update({view, docChanged:false, selectionSet:false});
        const unserved = snapshot(state.update({changes:{from:state.doc.length, insert:' '}}).state);
        assert.equal(unserved[0], view.viewport.to);
        wake();
        const visible = snapshot();
        assert.equal(visible[0], view.viewport.to);
        wake();
        const full = snapshot();
        assert.equal(full[0], state.doc.length);
        view.dispatch({changes: {from:state.doc.length, insert:' '}});
        while (syntaxParserRunning(view)) wake();
        const edited = snapshot();
        assert.equal(edited[0], state.doc.length + 1);
        view.worker.destroy();
        console.log(JSON.stringify({name, head, part, repeats, tail, unserved, visible, full, edited}));
    }
} finally { rmSync(scratch, {recursive:true, force:true}); }
