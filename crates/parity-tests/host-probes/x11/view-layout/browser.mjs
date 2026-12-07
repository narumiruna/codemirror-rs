import {history, historyKeymap} from '@codemirror/commands';
import {EditorState, StateField} from '@codemirror/state';
import * as cm from '@codemirror/view';

const source = 'ab אבג cd ef gh ij\nsecond\nthird\nfourth\nfifth\nlast';
class Box extends cm.WidgetType {
    constructor(block) { super(); this.block = block; }
    toDOM() {
        const e = document.createElement(this.block ? 'div' : 'span');
        e.className = this.block ? 'block-box' : 'inline-box';
        Object.assign(e.style, {
            display: this.block ? 'block' : 'inline-block', width: this.block ? '100%' : '18px',
            height: this.block ? '20px' : '10px', background: this.block ? '#bd5141' : '#167d52',
        });
        return e;
    }
}
const boxes = StateField.define({
    create: () => cm.Decoration.set([
        cm.Decoration.widget({widget:new Box(false), side:-1}).range(2),
        cm.Decoration.widget({widget:new Box(true), block:true, side:-1}).range(source.indexOf('second')),
    ]),
    update: (old,tr) => old.map(tr.changes), provide: f => cm.EditorView.decorations.from(f),
});
document.body.style.margin = '0';
const view = new cm.EditorView({parent:document.body, state:EditorState.create({doc:source, selection:{anchor:1}, extensions:[
    cm.EditorView.domEventHandlers({keydown:e=>e.key==='q'}),
    boxes, history(), cm.keymap.of(historyKeymap), cm.EditorView.lineWrapping, cm.drawSelection({cursorBlinkRate:0}),
    cm.EditorView.theme({
        '&': {width:'96px'}, '.cm-content': {padding:'0'}, '.cm-line': {padding:'0'},
        '.cm-scroller': {height:'92px',overflow:'auto',scrollbarWidth:'none',font:'16px/24px "DejaVu Sans Mono", "DejaVu Sans"'},
    }),
]})});
view.focus();
const output = [];
function point(i,frac) {
    const r = view.coordsForChar(i);
    return [Math.round(r.left+(r.right-r.left)*frac), Math.round((r.top+r.bottom)/2)];
}
function geometry() {
    const group = view.lineBlockAt(19);
    output.push(`blocks range=${group.from}..${group.to} top=${group.top} height=${group.height} parts=${group.type.length} atHeight=${view.lineBlockAtHeight(group.top+1).from} content=${view.contentHeight}`);
    const tops = new Map();
    for (let i=0; i<18; i++) {
        const {top} = view.coordsForChar(i);
        if (!tops.has(top)) tops.set(top,i);
    }
    const box = view.dom.querySelector('.inline-box').getBoundingClientRect();
    const block = view.dom.querySelector('.block-box').getBoundingClientRect();
    output.push(`rows ${[...tops.values()].join(',')} blockTop=${block.top}`);
    const cells = Array.from({length:18}, (_,i) => {
        const r = view.coordsForChar(i);
        return `${i}:${[r.left,Math.round(r.top),r.right,Math.round(r.bottom)].join(',')}`;
    });
    output.push('cells '+cells.join(' '));
    const carets = [2,3,6,7,16,19].flatMap(i=>[-1,1].map(side=>{
        const r=view.coordsAtPos(i,side); return i+'/'+side+':'+[r.left,r.top,r.bottom].map(Math.round).join(',');
    }));
    output.push('carets '+carets.join(' '));
    const [a,b,c,tail] = [3,4,5,source.indexOf('ij')].map(i => view.coordsForChar(i));
    const hit = (x,y) => view.posAtCoords({x,y});
    output.push(`geometry rtl=${a.left>b.left && b.left>c.left} wrap=${tail.top>a.top} hit=${hit(...point(4,0.2))} inline=${hit(box.x+box.width/2,box.y+box.height/2)} block=${hit(block.x+6,block.y+block.height/2)}`);
}
async function pixels(label,png) {
    const img = new Image(); img.src = 'data:image/png;base64,'+png; await img.decode();
    const canvas = document.createElement('canvas'); canvas.width = img.width; canvas.height = img.height;
    const ctx = canvas.getContext('2d'); ctx.drawImage(img,0,0);
    const data = ctx.getImageData(0,0,96,92).data;
    const color = (x,y) => { const i=(y*96+x)*4; return data[i]<<16 | data[i+1]<<8 | data[i+2]; };
    if (label !== 'selection') {
        const counts = new Map();
        for (let y=0; y<92; y++) for (let x=0; x<96; x++) {
            const rgb=color(x,y); counts.set(rgb,(counts.get(rgb)??0)+1);
        }
        if (label === 'reflow') { output.push(`reflow inlineGone=${!counts.has(0x167d52)} blockKept=${counts.get(0xbd5141)>=300}`); return; }
        output.push(`paint inline=${counts.get(0x167d52)>=80} block=${counts.get(0xbd5141)>=300} ink=${counts.get(0)>5} caret=${color(9,4)<0x505050}`);
    } else {
        const selected = i => {
            const r=view.coordsForChar(i);
            return color(Math.floor((r.left+r.right)/2),Math.round(r.top)+1)===0xd7d4f0;
        };
        output.push(`paint selected=${selected(3)} gap=${selected(5)}`);
    }
}
let finish; const done = new Promise(r => finish=r);
globalThis.scene = {
    exports:Object.keys(cm).sort(), point, geometry, pixels, finish,
    selection() { const s=view.state.selection.main; output.push(`drag anchor=${s.anchor} head=${s.head}`); },
    input(label) { output.push(`${label} first=${view.state.doc.line(1).text} head=${view.state.selection.main.head}`); },
    blocked() { output.push('blocked unchanged='+(view.state.doc.toString()===source)); },
    scroll() { output.push(`wheel moved=${view.scrollDOM.scrollTop>0} translated=${view.coordsAtPos(0).top<0}`); },
    reveal() {
        const end=view.state.doc.length;
        view.dispatch({selection:{anchor:end}, effects:cm.EditorView.scrollIntoView(end,{y:'end',yMargin:0})});
    },
    revealed() {
        const end=view.state.doc.length, r=view.coordsAtPos(end);
        const visible=r.bottom<=view.scrollDOM.getBoundingClientRect().bottom+1 && r.top>=0;
        output.push(`reveal visible=${visible} hit=${view.posAtCoords({x:r.left+1,y:(r.top+r.bottom)/2})===end}`);
    },
};
await done; globalThis.nativeSupport=output; view.destroy();
