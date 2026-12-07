// Reference capture: Linux Chrome for Testing 159.0.8154.6, device scale 1.
// capture_browser_fixture.mjs <archives> <chrome> @codemirror/theme-one-dark,@codemirror/lang-markdown browser.mjs driver.mjs
import {Compartment, EditorState} from '@codemirror/state';
import {Decoration, EditorView, getPanel, highlightActiveLineGutter, lineNumbers, showPanel, showTooltip} from '@codemirror/view';
import {ensureSyntaxTree, HighlightStyle, syntaxHighlighting} from '@codemirror/language';
import {markdown} from '@codemirror/lang-markdown';
import {htmlLanguage} from '@codemirror/lang-html';
import {javascriptLanguage} from '@codemirror/lang-javascript';
import {oneDark} from '@codemirror/theme-one-dark';
import {tags} from '@lezer/highlight';

const doc = 'é(Host\n\n> <script>let Value = 10\n> Value</script>\n\nAfter\n[Word    gyp    Word](url)';
const outer = EditorView.outerDecorations.of(Decoration.set([Decoration.mark({attributes:{
    style:'text-decoration:line-through solid #ff0000 3px;',
}}).range(doc.lastIndexOf('['),doc.length), Decoration.mark({attributes:{
    class:'probe-stack', style:'text-decoration:underline solid #00aa55 6px;',
}}).range(doc.lastIndexOf('    '),doc.length)]));
const host = (color, fill) => EditorView.theme({'&':{color}, '.cm-matchingBracket':{backgroundColor:fill}});
const red = host('#bd3355', '#427a6b'), green = host('#19834a', '#a34723');
const hostBracket = EditorView.decorations.of(Decoration.set([Decoration.mark({class:'cm-matchingBracket'}).range(1,2)]));
const placed = (topText,topFill,bottomText,bottomFill,cell) => EditorView.theme({
    '.cm-panels.cm-panels-top':{color:topText,backgroundColor:topFill},
    '.cm-panels.cm-panels-bottom':{color:bottomText,backgroundColor:bottomFill},
    '.cm-activeLineGutter':{color:cell},
});
const a = placed('#f4efdc','#30281f','#d4f3ce','#183319','#ff8f93');
const b = placed('#d1eaff','#163d6a','#ffbbed','#481032','#67ccaa');
const html = syntaxHighlighting(HighlightStyle.define([], {scope:htmlLanguage, all:{color:'#e76820'}}));
const js = syntaxHighlighting(HighlightStyle.define([{tag:tags.keyword, color:'#20d6ae'}],
    {scope:javascriptLanguage, all:{color:'#dd7733'}}));
const top = () => {
    const dom = document.createElement('label');
    dom.append('Panel', Object.assign(document.createElement('input'), {className:'cm-textfield'}));
    return {dom, top:true};
};
const bottom = () => ({dom:Object.assign(document.createElement('div'),{textContent:'Bottom'})});
const tooltip = {pos:doc.length, create() {
    return {dom:Object.assign(document.createElement('div'), {textContent:'Tooltip'})};
}};
const slot = new Compartment();
const parent = document.body.appendChild(document.createElement('div'));
parent.style.cssText='width:650px; font:24px "DejaVu Sans Mono";';
const open = (doc, extensions) => new EditorView({state:EditorState.create({doc, extensions}), parent});
const view = open(doc, [markdown(), outer, slot.of([js, html, oneDark, red, green, a, b]), showPanel.of(top), showPanel.of(bottom), lineNumbers(), highlightActiveLineGutter(), showTooltip.of(tooltip)]);
view.dom.style.marginBottom = '16px';
view.focus();
const out = [];
let checks = [];
function css(node, prop) {
    const css = getComputedStyle(node)[prop];
    if (!/^rgb\(\d+, \d+, \d+\)$/.test(css)) throw Error(`${prop}: ${css}`);
    return css.match(/\d+/g).map(x => Number(x).toString(16).padStart(2,'0')).join('');
}
function sample(label) {
    if (!ensureSyntaxTree(view.state, doc.length)) throw Error('incomplete tree');
    view.measure();
    checks = [];
    const area = (box, color, label) => {
        checks.push([Math.round(box.x), Math.round(box.y), Math.round(box.right), Math.round(box.bottom), color, label]);
        return color;
    };
    // Use rendered character boxes, not highlight classes or synthesized tags.
    const glyph = at => {
        const pos = view.domAtPos(at);
        if (pos.node.nodeType !== Node.TEXT_NODE || !view.coordsAtPos(at)) throw Error(`missing text at ${at}`);
        const range = document.createRange();
        range.setStart(pos.node,pos.offset); range.setEnd(pos.node,pos.offset+1);
        return area(range.getBoundingClientRect(), css(pos.node.parentElement,'color'), `character ${at}`);
    };
    const field = getPanel(view, top).dom.querySelector('input');
    const panel = field.closest('.cm-panels');
    const tip = view.dom.querySelector('.cm-tooltip');
    const border = getComputedStyle(panel).borderBottomWidth;
    const box = view.dom.getBoundingClientRect();
    const outline = view.hasFocus ? css(view.dom,'outlineColor') : '-';
    area(new DOMRect(box.right-50,box.bottom,36,1), outline === '-'?'ffffff':outline, 'outline');
    const pb = panel.getBoundingClientRect();
    area(new DOMRect(pb.right-10,pb.bottom-1,6,1),css(panel,'borderBottomColor'),'panel edge');
    area(new DOMRect(pb.right-10,pb.top+2,6,3),css(panel,'backgroundColor'),'panel fill');
    const fb = field.getBoundingClientRect();
    const focused = field.matches(':focus-visible');
    const fieldEdge = css(field,focused?'outlineColor':'borderTopColor');
    area(new DOMRect(fb.x+10,fb.top,16,1),fieldEdge,'input top edge');
    if (focused) {
        area(new DOMRect(fb.x+10,fb.top+1,16,1),fieldEdge,'input inner ring');
        area(new DOMRect(fb.right,fb.y+8,1,6),'ffffff','input outer ring');
    }
    const bot = getPanel(view,bottom).dom.parentElement;
    const gutter = view.dom.querySelector('.cm-lineNumbers .cm-activeLineGutter');
    if (gutter.textContent!=='1') throw Error('missing active line number');
    const gb = gutter.getBoundingClientRect();
    area(gb,css(gutter,'color'),'active number');
    area(bot.getBoundingClientRect(),css(bot,'color'),'bottom text');
    area(bot.getBoundingClientRect(),css(bot,'backgroundColor'),'bottom fill');
    // A whitespace column isolates both strokes from glyph ink.
    const space = view.domAtPos(doc.indexOf('    ')+2);
    const gap = document.createRange(); gap.setStart(space.node,space.offset); gap.setEnd(space.node,space.offset+1);
    const col = gap.getBoundingClientRect();
    area(col,'ff0000','ancestor strike');
    const link = getComputedStyle(space.node.parentElement).textDecorationLine.includes('underline') ? css(space.node.parentElement,'textDecorationColor') : '-';
    if (link!=='-') area(col,link,'syntax underline');
    const tb = tip.getBoundingClientRect();
    area(tb,css(tip,'color'),'tooltip text'); area(tb,css(tip,'backgroundColor'),'tooltip fill');
    out.push([label, view.hasFocus?'editor':field===document.activeElement?'field':'other',
        glyph(doc.indexOf('Host')+1), glyph(doc.indexOf('script')+1), glyph(doc.indexOf('let')+1),
        glyph(doc.indexOf('Value')+1), glyph(doc.lastIndexOf('Value')+1), glyph(doc.lastIndexOf('> Value')),
        glyph(doc.indexOf('After')+1), css(panel,'color'), css(panel,'backgroundColor'),
        border==='0px'?'-':`${border}:${css(panel,'borderBottomColor')}`, fieldEdge,
        css(tip,'color'), css(tip,'backgroundColor'),outline,css(bot,'color'),css(bot,'backgroundColor'),css(gutter,'color'),`ff0000/${link}`].join(' '));
    const mark = view.contentDOM.querySelector('.cm-matchingBracket');
    if (mark) {
        const fill = css(mark, 'backgroundColor');
        area(mark.getBoundingClientRect(), fill, 'host bracket');
        out.push(`bracket ${label} ${fill}`);
    }
}
let peer, done, control;
const wait = new Promise(resolve => {done=resolve;});
globalThis.themeScene = {
    sample(label) {sample(label); return checks;},
    disableSkipInk() {
        control=document.head.appendChild(document.createElement('style'));
        control.textContent='.cm-content * { text-decoration-skip-ink:none !important }';
    },
    restyleStack() {
        control=document.head.appendChild(document.createElement('style'));
        control.textContent='.probe-stack { text-decoration: underline solid #415afb 8px !important } .probe-stack span { text-decoration-color:#ed822a !important; text-decoration-thickness:4px !important }';
    },
    // Capture the underline at a blank column, then inspect that same row
    // across three descenders. A second blank isolates two nested underlines.
    inspectInk(ctx,label) {
        const box = (at,len) => {
            const pos=view.domAtPos(at), range=document.createRange();
            range.setStart(pos.node,pos.offset); range.setEnd(pos.node,pos.offset+len);
            const r=range.getBoundingClientRect();
            return [Math.ceil(r.left), Math.ceil(r.top), Math.floor(r.right), Math.floor(r.bottom)];
        };
        const gap=box(doc.indexOf('    ')+1,1), stack=box(doc.lastIndexOf('    ')+1,1);
        const pixel=(x,y) => {
            const [r,g,b]=ctx.getImageData(x,y,1,1).data; return r<<16|g<<8|b;
        };
        const center=b=>Math.floor((b[0]+b[2])/2);
        let row=-1, outer=false, inner=false;
        const bands=[];
        const base=pixel(center(gap),gap[1]);
        const alternate=label==='restyled';
        const face=getComputedStyle(view.domAtPos(doc.indexOf('gyp')).node.parentElement);
        ctx.font=`${face.fontSize} ${face.fontFamily}`;
        const baseline=stack[1]+ctx.measureText('M').fontBoundingBoxAscent;
        for(let y=baseline-12;y<baseline+14;y++) {
            const color=pixel(center(stack),y);
            if(color===base) continue;
            const last=bands.at(-1);
            if(last && last.color===color && last.end===y) last.end++;
            else bands.push({color,start:y,end:y+1});
        }
        const geometry=bands.map(({color,start,end})=>`${color.toString(16).padStart(6,'0')}@${start-baseline}+${end-start}`).join('/');
        for(let y=baseline-12;y<baseline+12;y++) {
            if(pixel(center(gap),y)===0x7d8799) row=y;
            const p=pixel(center(stack),y); outer ||= p===(alternate?0x415afb:0x00aa55); inner ||= p===(alternate?0xed822a:0x7d8799);
        }
        if(label==='light') {
            if(!outer || inner) throw Error('missing isolated outer underline after theme removal');
            out.push(`decoration ${label} ${geometry}`);
            return;
        }
        if(row<0 || !inner) throw Error('missing syntax underline at blank column');
        const gapAt=at=>{
            const b=box(at,1);
            for(let x=b[0];x<b[2];x++) {
                const p=pixel(x,row);
                if(p===base) return 'gap';
                if((label==='no-skip' || at===doc.indexOf('Word')+1) && p!==0x7d8799)
                    throw Error(`${label}: incomplete underline at ${x},${row}`);
            }
            return 'solid';
        };
        const holes=[0,1,2].map(i=>gapAt(doc.indexOf('gyp')+i));
        const flat=gapAt(doc.indexOf('Word')+1);
        if(flat!=='solid') throw Error('unexpected gap below o');
        out.push(`decoration ${label} ${geometry} gyp=${holes.join('/')} o=${flat}`);
        if(alternate) control.remove();
        if(label==='no-skip') {
            control.remove();
            if(holes.includes('gap') || !outer) throw Error('continuous, stacked underlines expected with skip-ink:none');
            return;
        }
        if(!outer || holes.includes('solid')) throw Error(`${label}: ${geometry} gyp=${holes} outer=${outer}`);
    },
    peer() {peer=open('',[green,red,oneDark,html,js,b,a]);},
    field() {const r=getPanel(view,top).dom.querySelector('input').getBoundingClientRect(); return [r.x+5,r.y+5];},
    body() {const r=view.contentDOM.getBoundingClientRect(); return [r.right-8,r.top+10];},
    light() {peer.destroy(); view.dispatch({effects:slot.reconfigure([red,green,hostBracket])});},
    lightPeer() {peer=open('',[green,red]);},
    done,
};
await wait;
peer.destroy(); view.destroy();
globalThis.nativeSupport = out;
