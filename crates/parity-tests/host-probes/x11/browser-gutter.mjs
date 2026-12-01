import {EditorView, gutter, GutterMarker, highlightActiveLineGutter, lineNumbers} from '@codemirror/view';
import {foldGutter} from '@codemirror/language';
import {json} from '@codemirror/lang-json';
import {oneDark} from '@codemirror/theme-one-dark';

const source = '{\r\n  "é": "alpha beta gamma delta epsilon zeta eta theta",\r\n  "猫": true\r\n}';
class Spacer extends GutterMarker {
    constructor(rows) { super(); this.rows = rows; }
    toDOM() { return document.createTextNode(String(this.rows)); }
}
const style = EditorView.theme({
    '&':{width:'376px',fontFamily:'DejaVu Sans Mono',fontSize:'16px'},
    '.cm-content':{fontFamily:'inherit',lineHeight:'24px'},
    '.cm-gutters':{lineHeight:'24px'},
});
const view = new EditorView({doc:source,parent:document.body,extensions:[
    oneDark,style,EditorView.lineWrapping,json(),lineNumbers(),highlightActiveLineGutter(),foldGutter(),
    gutter({class:'probe-initial',side:'after',initialSpacer:view=>new Spacer(view.state.doc.lines)}),
]});
view.focus();
const traces = [];
const list = () => Array.from(view.dom.querySelectorAll('.cm-lineNumbers .cm-gutterElement'))
    .filter(row => row.style.visibility !== 'hidden');
const placeholder = () => view.dom.querySelector('.cm-foldPlaceholder');
const selector = () => view.dom.querySelector('.cm-foldGutter .cm-gutterElement:not([style*="hidden"]) span');
const first = () => list()[0];
function color(label,el) {
    const color = getComputedStyle(el).backgroundColor.match(/\d+/g).slice(0,3)
        .map(value=>Number(value).toString(16).padStart(2,'0')).join('');
    traces.push(`paint=${label} value=#${color}`);
}
function report(event) {
    const firstBounds = first().getBoundingClientRect();
    const glyph = selector();
    const tip = placeholder();
    if (tip && (tip.title !== 'unfold' || tip.ariaLabel !== 'folded code')) throw Error('Lost fold label');
    const rows = list().map((row,index) => {
        const wraps = Math.round(row.getBoundingClientRect().height / 24);
        return `${row.textContent}x${wraps}${row.classList.contains('cm-activeLineGutter') ? '*' : ''}${index === 0 ? glyph.textContent : ''}`;
    });
    if (Math.abs(glyph.getBoundingClientRect().top - firstBounds.top)>24) throw Error('Misaligned fold control');
    const spacer = view.dom.querySelector('.probe-initial .cm-gutterElement[style*="hidden"]').textContent;
    const bytes = new TextEncoder().encode(view.state.sliceDoc(0,view.state.selection.main.head)).length;
    let extra = '-';
    if (tip) {
        const label = document.createRange();
        label.selectNodeContents(tip);
        const {marginLeft,marginRight} = getComputedStyle(tip);
        extra = Math.round(tip.getBoundingClientRect().width - label.getBoundingClientRect().width
            + Number.parseFloat(marginLeft) + Number.parseFloat(marginRight));
    }
    traces.push(`gutter=${event} rows=[${rows}] placeholder=${tip?.textContent ?? '-'} extra=${extra} spacer=${spacer} head=${bytes} focused=${view.hasFocus}`);
}
function point(el,relativeY = .5) {
    const {left,top,width,height} = el.getBoundingClientRect();
    return {x:left+width/2,y:top+height*relativeY};
}
view.dom.addEventListener('keydown',event => {
    if (event.key !== 'F2') return;
    event.preventDefault();
    view.dispatch({changes:{from:view.state.doc.length,insert:'\n'}});
});
globalThis.gutterProbe = {
    report,
    async settle() { for (let i=0; i<3; i++) await new Promise(resolve=>requestAnimationFrame(resolve)); },
    number() {
        const row = list()[1];
        if (row.getBoundingClientRect().height < 47) throw Error('Second line did not wrap');
        return point(row,.8);
    },
    fold() { return point(selector()); },
    unfold() { return point(placeholder()); },
    sample() {
        color('gutter',view.dom.querySelector('.cm-gutters-before'));
        color('gutter-active',first());
    },
    finish() {
        const bytes = new TextEncoder().encode(traces.join('\n')+'\n');
        document.getElementById('capture').textContent = btoa(String.fromCharCode(...bytes));
    },
};
