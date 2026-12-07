// Run in Chromium using capture_browser_fixture.mjs. Keep real EditorView
// updates, host timers and idle delivery. Control only the worker's clock.
import {Compartment, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {syntaxParserRunning, syntaxTree} from '@codemirror/language';
import {css} from '@codemirror/lang-css';
import {json} from '@codemirror/lang-json';
import {less} from '@codemirror/lang-less';
import {sass} from '@codemirror/lang-sass';

const request = window.requestIdleCallback.bind(window), now = Date.now;
let next;
window.requestIdleCallback = (work, options) => request(deadline => {
    const phase = next;
    if (!phase) return work(deadline);
    next = null;
    Date.now = phase.clock;
    try { work(deadline); phase.resolve(); }
    catch (error) { phase.reject(error); }
    finally { Date.now = now; }
}, options);
const delivered = clock => new Promise((resolve, reject) => { next = {clock,resolve,reject}; });
const rows = [];
try {
    for (const [dialect, support] of [['css',css()],['less',less()],['scss',sass()],['sass',sass({indented:true})],['json',json()]]) {
        const slot = new Compartment();
        const view = new EditorView({parent:document.body, state:EditorState.create({doc:'/* comment */\n'.repeat(700), extensions:slot.of(css())})});
        try {
            // Observe the actual installed plugin, not a second worker instance.
            let worker;
            const get = view.plugin;
            view.plugin = function(p) {return worker = get.call(this,p);};
            if (!syntaxParserRunning(view)) throw Error('missing first wake');
            delete view.plugin;
            let tick = 0;
            await delivered(() => ++tick > 2 ? 4101 : 1000);
            if (worker.chunkBudget !== -101) throw Error(`unexpected spent pool: ${worker.chunkBudget}`);
            view.dispatch({effects:slot.reconfigure(support),selection:{anchor:0}});
            const prior = syntaxTree(view.state);
            await delivered(() => 4101);
            const unchanged = syntaxTree(view.state) === prior;
            view.focus();
            const credit = [];
            for (const pos of [1,2,3]) {
                view.dispatch({selection:{anchor:pos}});
                const before=syntaxTree(view.state), budget=worker.chunkBudget;
                await delivered(() => 31000);
                credit.push([budget,syntaxTree(view.state)!==before]);
            }
            rows.push(JSON.stringify({dialect, unchanged, credit}));
        } finally {view.destroy();}
    }
    globalThis.nativeSupport = rows;
} finally {window.requestIdleCallback=request; Date.now=now;}
