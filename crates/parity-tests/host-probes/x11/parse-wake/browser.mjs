import {EditorView} from '@codemirror/view';
import {Compartment} from '@codemirror/state';

// Forward to the platform. Count parser callbacks only, not layout frames.
const idle = window.requestIdleCallback.bind(window);
const wakes = [];
window.requestIdleCallback = (callback, options) => idle(deadline => {
    if (options?.timeout === 400) wakes.push(performance.now());
    callback(deadline);
}, options);
const {Language, syntaxTree, syntaxTreeAvailable, syntaxParserRunning} = await import('@codemirror/language');
const {wast} = await import('@codemirror/lang-wast');
const rows = [];
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
function check(ok, why) { if (!ok) throw new Error(why); }

for (const phase of ['scroll', 'edit', 'detach']) {
    const doc = (';;' + 'x'.repeat(76) + '\n').repeat(256);
    const slot = new Compartment(), events = [];
    const parent = document.body.appendChild(document.createElement('div'));
    const woke = wakes.length, start = performance.now();
    const view = new EditorView({parent, doc, extensions:[slot.of(wast()),
        EditorView.theme({'&':{height:'100px'}, '.cm-scroller':{overflow:'auto'}}),
        EditorView.updateListener.of(u => {
            if (u.transactions.some(tr => tr.effects.some(e => e.is(Language.setState)))) {
                const through = u.state.field(Language.state).context.treeLen;
                events.push(through === u.state.doc.length ? 'full' :
                    through === u.view.viewport.to ? 'visible' : 'other');
            }
        })]});
    try {
        const initial = view.state, oldTree = syntaxTree(initial);
        view.dispatch({effects:EditorView.scrollIntoView(view.state.doc.line(91).from, {y:'start'})});
        const vp = view.viewport.to;
        check(vp > 3000 && vp < doc.length - 1000 && !syntaxTreeAvailable(view.state, vp), 'expected a distant viewport');
        if (phase === 'edit') {
            view.dispatch({changes:{from:doc.length, insert:')'}});
            check(syntaxTreeAvailable(view.state, vp) && !syntaxTreeAvailable(view.state), 'edit must stop at reported geometry');
        }
        check(woke === wakes.length && !events.length && syntaxParserRunning(view), 'unexpected immediate parse');
        if (phase === 'detach') {
            view.dispatch({effects:slot.reconfigure([])});
            await wait(550);
            check(!syntaxParserRunning(view) && wakes.length === woke && !events.length, 'detached parser received work');
        } else {
            const until = performance.now() + 5000;
            while (syntaxParserRunning(view) && performance.now() < until) await wait(10);
            check(!syntaxParserRunning(view) && syntaxTreeAvailable(view.state), 'failed to finish');
            check(wakes[woke] - start >= 95, 'first idle wake bypassed minimum pause');
            check(syntaxTree(initial) === oldTree && oldTree.length < vp, 'retained tree changed');
            if (phase === 'edit') check(syntaxTree(view.state).topNode.lastChild.type.isError, 'edit was lost');
        }
        rows.push(phase + ' ' + (events.join(',') || 'silent'));
    } finally { view.destroy(); parent.remove(); }
}
globalThis.nativeSupport = rows;
