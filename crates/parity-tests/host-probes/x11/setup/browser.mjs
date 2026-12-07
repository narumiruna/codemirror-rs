// capture_browser_fixture.mjs <archives> <chrome> codemirror browser.mjs driver.mjs
import {basicSetup, minimalSetup, EditorView} from 'codemirror';
import {Compartment, EditorState, Prec, Transaction} from '@codemirror/state';
import {keymap} from '@codemirror/view';
import {selectAll} from '@codemirror/commands';
import {CompletionContext, pickedCompletion} from '@codemirror/autocomplete';

const preset = new Compartment(), language = new Compartment(), binding = new Compartment();
const calls = [], edits = [], routes = [], output = [];
function autocomplete(ctx) {
    calls.push(`${ctx.pos}:${ctx.explicit ? 'explicit' : 'typed'}`);
    const word = ctx.matchBefore(/a$/);
    if (!ctx.explicit && !word) return null;
    return {from:word?.from ?? ctx.pos, filter:false, options:[{label:'alpha'}, {label:'alpine'}], commitCharacters:['.']};
}
const source = EditorState.languageData.of(() => [{autocomplete}]);
const down = keymap.of([{key:'ArrowDown', run:selectAll}]);
const mounted = location.hash === '#go-mounted';
const go = mounted || location.hash === '#go' ? (await import('@codemirror/lang-go')).go() : null;
const support = mounted ? [(await import('@codemirror/lang-yaml')).yamlFrontmatter({content:go.language}), go.support] : go;
const syntaxTree = mounted ? (await import('@codemirror/language')).syntaxTree : null;
const view = new EditorView({parent:document.body, doc:go ? 'var v=z; var zzA,zzB=1,2' : '🦀 ', extensions:[
    binding.of(go ? [] : Prec.high(down)), preset.of(go ? basicSetup : minimalSetup), language.of(support ?? source),
    EditorView.updateListener.of(update => {
        for (const tr of update.transactions) if (tr.docChanged) {
            const item = tr.annotation(pickedCompletion);
            let label = item?.label ?? '-';
            if (go && item) {
                const state = tr.startState, at = state.selection.main.head;
                const local = state.languageDataAt('autocomplete', at)[1];
                const same = local(new CompletionContext(state, at, true)).options.includes(item);
                const nested = mounted && syntaxTree(state).topNode.name !== 'SourceFile' && go.language.isActiveAt(state, at);
                label += !same ? '=copy' : nested ? '=mounted-source' : '=source';
            }
            edits.push(`${tr.annotation(Transaction.userEvent)}:${label}:${tr.newDoc}`);
        }
    }),
]});
// Listen after CodeMirror. A commit key can publish a pick without consuming
// the native text key. Observe the actual browser default action decision.
view.contentDOM.addEventListener('keydown', event => {
    const key = event.ctrlKey && event.key === ' ' ? 'start' : event.key;
    if (['start','ArrowDown','.'].includes(key)) {
        if (!event.isTrusted) throw Error('expected browser key delivery');
        routes.push(`${key}:${event.defaultPrevented}`);
    }
});
const outside = document.body.appendChild(document.createElement('button'));
outside.textContent = 'Outside'; outside.style.cssText = 'position:absolute;top:165px;left:8px';
let done;
const wait = new Promise(resolve => {done = resolve;});
const center = box => [box.x + box.width / 2, box.y + box.height / 2];
const fill = node => {
    const r = node.getBoundingClientRect();
    return [Math.floor(r.right-2), Math.floor(r.bottom-2)];
};
globalThis.setupScene = {
    click() { const r = view.contentDOM.getBoundingClientRect(); return [r.right-20, center(r)[1]]; },
    outside() { return center(outside.getBoundingClientRect()); },
    goPrefix() { const r=view.coordsAtPos(7); return [r.left,(r.top+r.bottom)/2]; },
    option() { return center(view.dom.querySelectorAll('[role=option]')[1].getBoundingClientRect()); },
    configure(mode) {
        const effects = mode === 'bare-basic' ? [preset.reconfigure([basicSetup, basicSetup]), language.reconfigure([])] :
            mode === 'source' ? language.reconfigure(source) : mode === 'highest' ? binding.reconfigure(Prec.highest(down)) :
            preset.reconfigure(minimalSetup);
        view.dispatch({effects});
    },
    sample(label) {
        view.observer.flush(); view.measure();
        const rows = [...view.dom.querySelectorAll('.cm-tooltip-autocomplete [role=option]')];
        const numbers = [...view.dom.querySelectorAll('.cm-lineNumbers .cm-gutterElement')].filter(n => n.style.visibility !== 'hidden');
        const line = view.dom.querySelector('.cm-line');
        const positions = [fill(line), numbers.length ? fill(numbers[0]) : fill(line), ...(rows.length ? rows.map(fill) : [[250,100],[250,125]])];
        const {anchor,head} = view.state.selection.main;
        output.push(JSON.stringify([label, view.hasFocus, view.state.doc.toString(), anchor, head,
            numbers.map(n=>n.textContent), rows.map(n=>n.querySelector('.cm-completionLabel').textContent+(n.ariaSelected==='true'?'*':'')), calls.splice(0), edits.splice(0), routes.splice(0)]));
        return positions;
    },
    pixels(colors) {output.push('pixels '+colors.join(' '));}, done,
};
await wait;
view.destroy(); globalThis.nativeSupport = output;
