// node lezer_worker_error.mjs <offline archive root> > lezer_worker_error.json
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {resolve, join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'lezer-worker-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const timers = new Map();
    let id = 0;
    Date.now = () => 1000;
    globalThis.setTimeout = fn => { timers.set(++id, fn); return id; };
    globalThis.clearTimeout = key => timers.delete(key);
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {Language, syntaxTree, syntaxParserRunning} = await load('@codemirror/language');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const slot = new Compartment();
    const lang = lezerLanguage.configure({strict:true}, 'hosted grammar');
    const part = 'Rule { "🦀" }\n', repeat = 430, bad = '@unknown';
    const at = part.length * repeat;
    const state = EditorState.create({doc: part.repeat(repeat) + bad, extensions:[slot.of(lang)]});
    const view = {state, viewport:{from:0,to:3000}, hasFocus:true,
        plugin(def) { return this.worker ??= def.create(this); },
        dispatch(spec) {
            const tr = this.state.update(spec);
            this.state = tr.state;
            this.worker.update({view:this,docChanged:tr.docChanged,selectionSet:!!tr.selection});
        }};
    assert(syntaxParserRunning(view));
    function wake() {
        assert.equal(timers.size,1);
        const [[ticket,fn]] = timers;
        timers.delete(ticket); fn();
    }
    const prefix = syntaxTree(state);
    assert.throws(wake, new RegExp(`^SyntaxError: No parse at ${at}$`));
    assert.equal(syntaxTree(view.state),prefix);
    assert(!syntaxParserRunning(view));
    // Replacing the parser discards its failed live context before the repair.
    view.dispatch({effects:slot.reconfigure(lezerLanguage), changes:{from:at,to:at+bad.length,insert:'Tail { y }'}});
    while (syntaxParserRunning(view)) wake();
    const eof = view.state.field(Language.state).context.treeLen;
    assert.equal(eof,view.state.doc.length);
    const tail = syntaxTree(view.state).topNode.lastChild;
    console.log(JSON.stringify({part, repeat, bad, at, eof, tail:[tail.name,tail.from,tail.to]}));
    view.worker.destroy();
} finally { rmSync(scratch,{recursive:true,force:true}); }
