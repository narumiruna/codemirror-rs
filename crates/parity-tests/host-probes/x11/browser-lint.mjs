import {basicSetup, EditorView} from 'codemirror';
import {undoDepth} from '@codemirror/commands';
import {diagnosticCount, setDiagnostics} from '@codemirror/lint';
import {oneDark} from '@codemirror/theme-one-dark';

const view = new EditorView({doc:'aéb céd', parent:document.body, extensions:[basicSetup,oneDark]});
view.dispatch(setDiagnostics(view.state,[
    {from:1,to:2,severity:'error',message:'first'},
    {from:5,to:6,severity:'warning',message:'second',actions:[{
        name:'Replace',
        apply(view,from,to) {
            view.dispatch({changes:{from,to,insert:'猫'},userEvent:'input.fix'});
        },
    }]},
]));
function panel() { return view.dom.querySelector('.cm-panel-lint'); }
const events = [];
const paint = [];
function report(label) {
    view.observer.flush();
    view.measure();
    const doc = view.state.doc.toString(), byte = at => new TextEncoder().encode(doc.slice(0,at)).length;
    const {anchor,head} = view.state.selection.main;
    const box = panel();
    const focus = box?.contains(document.activeElement) ? 'list' : view.hasFocus ? 'editor' : 'other';
    const status = box ? 'open' : 'closed';
    const rows = box ? [...box.querySelectorAll('.cm-diagnosticText')].map(element => element.textContent).join(',') : '';
    const mark = view.contentDOM.querySelector('.cm-lintRange-active');
    const start = mark ? view.posAtDOM(mark,0) : 0;
    const active = mark ? `${byte(start)}..${byte(start + mark.textContent.length)}` : '-';
    const hover = hoverLabel() ?? '-';
    events.push(`event=${label} text=${doc} anchor=${byte(anchor)} head=${byte(head)} undo=${undoDepth(view.state)} lint panel=${status} focus=${focus} count=${diagnosticCount(view.state)} active=${active} rows=[${rows}] hover=${hover}`);
}
function hoverLabel() {
    return view.dom.querySelector('.cm-tooltip-lint .cm-diagnosticText')?.textContent;
}
function color(label,value) {
    const hex = value.match(/\d+/g).slice(0,3).map(value => Number(value).toString(16).padStart(2,'0')).join('');
    paint.push(`paint=${label} value=#${hex}`);
}
function sample() {
    const box = panel();
    for (const [label,style] of [
        ['lint-panel',getComputedStyle(box.closest('.cm-panels')).backgroundColor],
        ['lint-error',getComputedStyle(box.querySelector('.cm-diagnostic-error')).borderLeftColor],
        ['lint-warning',getComputedStyle(box.querySelector('.cm-diagnostic-warning')).borderLeftColor],
    ]) {
        color(label,style);
    }
}
view.focus();
report('f5');
let finish;
const captured = new Promise(resolve => { finish = resolve; });
globalThis.lintOracle = {
    report, sample, finish, hoverLabel,
    hoverPoint() {
        const box = view.contentDOM.querySelector('.cm-lintRange-error').getBoundingClientRect();
        return {x:box.left+box.width/4,y:box.top+box.height/2};
    },
    sampleHover() {
        const tooltip = view.dom.querySelector('.cm-tooltip-lint').closest('.cm-tooltip');
        color('lint-hover',getComputedStyle(tooltip).backgroundColor);
    },
    actionButton() {
        const box = panel().querySelector(".cm-diagnosticAction").getBoundingClientRect();
        return {x:box.left+box.width/2,y:box.top+box.height/2};
    },
    firstRow() {
        const box = panel().querySelector('.cm-diagnosticText').getBoundingClientRect();
        return {x:box.left+box.width/2,y:box.top+box.height/2};
    },
};
await captured;
globalThis.nativeSupport = [...paint,...events];
view.destroy();
