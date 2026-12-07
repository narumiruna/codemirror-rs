import {EditorState} from '@codemirror/state';
import {keymap} from '@codemirror/view';
import {MergeView} from '@codemirror/merge';
import {forceLinting, linter, setDiagnosticsEffect, lintKeymap, lintGutter} from '@codemirror/lint';

const events=[], transactions=[];
let published;
const firstPublication=new Promise(resolve=>{published=resolve});
const d={from:0,to:3,message:'fallback',severity:'error',source:'audit',
    renderMessage(view) {
        const strong=document.createElement('strong');
        strong.textContent=`review:${view.state.doc}`;
        strong.style.backgroundColor='#2fa578';
        return strong;
    },
    actions:[{name:'Patch', apply(view,from,to){view.dispatch({changes:{from:to,insert:`!${from}`}});}}],
};
const merge = new MergeView({parent:document.body,
    a:{doc:'old', extensions:[EditorState.readOnly.of(true),keymap.of(lintKeymap),lintGutter({hoverTime:240}),
        linter(view=>{if (!view.state.readOnly) throw Error('wrong pane'); return [d]}, {delay:60000})]}, b:{doc:'new'},
});
const a=merge.a, b=merge.b;
// Record the transactions delivered to the review pane, not MergeView's
// internal second transaction that synchronizes diff chunks after an edit.
await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
const dispatch=a.dispatchTransactions.bind(a);
a.dispatchTransactions=(trs,view)=>{
    for(const tr of trs){
        if(tr.effects.some(e=>e.is(setDiagnosticsEffect))) published();
        transactions.push(`${+tr.docChanged}:${+!!tr.selection}:${+tr.scrollIntoView}:${tr.effects.length}`);
    }
    dispatch(trs,view);
};
forceLinting(a); await firstPublication;
b.focus();
document.addEventListener('keydown',event=>{if(event.key==='F2'){a.focus();event.preventDefault();}});
let finish;
const running=new Promise(resolve=>{finish=resolve});
const marker=()=>a.dom.querySelector('.cm-lint-marker-error');
const tip=()=>a.dom.querySelector('.cm-tooltip-lint');
const list=()=>a.dom.querySelector('.cm-panel-lint ul');
function snapshot() {
    const pane=list()?.contains(document.activeElement)?'list':b.hasFocus?'B':a.hasFocus?'A':'other';
    const content=box=>{
        const node=box?.querySelector('strong');
        if(node && getComputedStyle(node).backgroundColor!=='rgb(47, 165, 120)') throw Error('missing custom diagnostic paint');
        return node?.textContent??'-';
    };
    events.push(`review A=${a.state.doc} B=${b.state.doc} focus=${pane} tip=${content(tip())} panel=${content(list())} selection=${a.state.selection.main.anchor}:${a.state.selection.main.head} tx=[${transactions.splice(0)}]`);
}
function at(what) {
    const box=({marker,tip,close:()=>a.dom.querySelector('.cm-panel-lint [name=close]'),peer:()=>b.contentDOM})[what]().getBoundingClientRect();
    return {x:box.left+box.width/2,y:box.top+box.height/2};
}
globalThis.review={snapshot,at,finish,margin(offset){const box=marker().getBoundingClientRect();return {x:box.right+offset,y:box.top+box.height/2}}};
await running;
globalThis.nativeSupport=events;
merge.destroy();
