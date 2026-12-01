// Capture with capture_browser_fixture.mjs and the pinned One Dark theme.
import {codeFolding, foldEffect} from '@codemirror/language';
import {Compartment, Prec} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const slot = new Compartment();
const surface = new Compartment();
const layout = EditorView.theme({'.cm-content':{fontSize:'20px'}});
const dark = EditorView.theme({}, {dark:true});
const a = EditorView.theme({'.cm-foldPlaceholder':{
    color:'#102030', backgroundColor:'#40608040',
    borderTopColor:'#aa1020', borderLeftColor:'#304050',
}});
const b = EditorView.theme({'.cm-foldPlaceholder':{
    borderRightColor:'#0480a0', borderBottomColor:'#90705080', borderTopColor:'transparent',
}});
const small = EditorView.theme({'.cm-content':{fontSize:'10px'}});
const named = {dark, stock:oneDarkTheme, a, b, 'high-b':Prec.high(b)};
const source = 'x{\n  🦀\n}end';
const view = new EditorView({doc:source,parent:document.body,extensions:[layout,surface.of([]),codeFolding(),slot.of([])]});
view.dispatch({effects:foldEffect.of({from:2,to:source.indexOf('}')})});
const read = () => view.contentDOM.querySelector('.cm-foldPlaceholder');
if (!read()) throw Error('Expected the actual fold widget');
const px = Number.parseFloat;
function hex(css) {
    const [,r,g,b,alpha=1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return [r,g,b,Math.round(alpha*255)].map(n=>Number(n).toString(16).padStart(2,'0')).join('');
}
function sample(layers,compact) {
    view.dispatch({effects:[slot.reconfigure(layers.map(name=>named[name])), surface.reconfigure(compact ? Prec.high(small) : [])]});
    const widget = read();
    if (widget.textContent !== '…' || widget.ariaLabel !== 'folded code' || view.state.doc.toString() !== source) throw Error('Unexpected fold');
    const css = getComputedStyle(widget);
    if (px(css.fontSize) !== (compact ? 10 : 20)) throw Error('Expected a different widget font size');
    const edges = ['Top','Right','Bottom','Left'].map(side=> {
        const style = css[`border${side}Style`];
        if (style === 'none') return null;
        if (style !== 'solid') throw Error(`Unexpected ${side} stroke: ${style}`);
        return [px(css[`border${side}Width`]),hex(css[`border${side}Color`])];
    });
    if (css.cursor !== 'pointer') throw Error(`Unexpected fold cursor ${css.cursor}`);
    return JSON.stringify({layers, compact, foreground:hex(css.color), background:hex(css.backgroundColor), edges,
        margin:[css.marginLeft,css.marginRight].map(px), padding:[css.paddingLeft,css.paddingRight].map(px),
        radius:px(css.borderTopLeftRadius)/px(css.fontSize),
    });
}
globalThis.nativeSupport = [[], ['dark'], ['stock'], ['a'], ['b','a'], ['a','b'],
    ['a','high-b'], ['a','stock'], ['stock','a','b'], ['dark','b'], ['b'], []]
    .map((layers,index)=>sample(layers,index>=10));
view.destroy();
