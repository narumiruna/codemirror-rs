import {EditorState, EditorSelection, Compartment, Prec} from '@codemirror/state';
import {EditorView,keymap} from '@codemirror/view';
import {autocompletion, currentCompletions, pickedCompletion, selectedCompletionIndex} from '@codemirror/autocomplete';

const infoEvents=[];let resolve,slow=true;
function info(item){const label=item.label;infoEvents.push('request:'+label);const dom=document.createElement('span');dom.textContent='About '+label;const result={dom,destroy:()=>infoEvents.push('destroy:'+label)};if(label==='two'&&slow){slow=false;return new Promise(r=>{resolve=()=>{infoEvents.push('resolved:two');r(result)}})}return result;}
const options=['one','two','three','four','five'].map((label,i)=>({label,displayLabel:`Shown ${label}`,type:'function',detail:'detail',info,section:i<2?'A':'B'}));
const output=[], overrides=new Compartment(), policy=new Compartment(); let picked='-', first=true;
const outside=document.body.appendChild(document.createElement('button'));outside.textContent='Outside';outside.style.cssText='position:absolute;left:420px;top:168px';
const source=(from,options)=>ctx=>ctx.explicit?{from,options,filter:false,validFor:()=>true,commitCharacters:['.','e','é']}:null;
const view=new EditorView({parent:document.body,state:EditorState.create({doc:'🦀 z',selection:EditorSelection.cursor(4),extensions:[
  policy.of(EditorState.readOnly.of(false)), Prec.highest(keymap.of([{key:'ArrowDown',run(){const handled=first;first=false;return handled}}])),
  autocompletion({maxRenderedOptions:2,addToOptions:[{position:90,render(){const badge=document.createElement('span');badge.setAttribute('role','img');badge.setAttribute('aria-label','verified');badge.style.cssText='display:inline-block;width:8px;height:8px;background:#f0f';return badge}}],positionInfo(_,list,option){return {style:`left:calc(100% + 18px);top:${option.top-list.top}px`}}}),overrides.of(autocompletion({override:[source(0,[]),source(3,options)]})),
  EditorView.updateListener.of(u=>{for(const tr of u.transactions) if(tr.annotation(pickedCompletion)) picked=tr.annotation(pickedCompletion).label})
]})}); view.focus();
let finish; const wait=new Promise(r=>finish=r);
globalThis.completionScene={
  report(s){output.push(s)}, resolve(){resolve()}, infoEvents(){output.push('info '+infoEvents.splice(0).join(','))},
  sample(){const s=view.state;output.push(`snapshot ${s.doc}|${s.selection.main.head}|${currentCompletions(s).length}|${selectedCompletionIndex(s)??-1}|${picked}|${view.hasFocus}`)},
  readOnly(){view.dispatch({effects:policy.reconfigure(EditorState.readOnly.of(!view.state.readOnly))})},
  disable(){view.dispatch({effects:overrides.reconfigure(autocompletion({override:[()=>new Promise(()=>{})]}))})},
  absent(){output.push(`absent ${!view.dom.querySelector('.cm-tooltip-autocomplete')}`)},
  selected(){const opt=view.dom.querySelector('[role=option][aria-selected]');const r=opt.getBoundingClientRect();return [r.right-5,(r.top+r.bottom)/2]},
  async pixels(data){
    const image=new Image(); image.src='data:image/png;base64,'+data; await image.decode(); const c=document.createElement('canvas');c.width=image.width;c.height=image.height;const ctx=c.getContext('2d');ctx.drawImage(image,0,0);
    const box=n=>n.getBoundingClientRect(), opt=view.dom.querySelector('[role=option][aria-selected]');const r=box(opt),info=box(view.dom.querySelector('.cm-completionInfo')), label=box(opt.querySelector('.cm-completionLabel'));
    const sample=(x,y)=>ctx.getImageData(x,y,1,1).data, rgb=(p)=>(p[0]<<16)|(p[1]<<8)|p[2];
    const ink=(r,test)=>{for(let y=Math.ceil(r.top)+1;y<r.bottom-1;y++)for(let x=Math.ceil(r.left)+1;x<r.right-1;x++)if(test(sample(x,y)))return true;return false};
    output.push(`paint ${rgb(sample(r.right-5,r.top+r.height/2)).toString(16)} label=${ink(label,p=>p[0]>180&&p[1]>180&&p[2]>180)} info=${ink(info,p=>Math.max(...p.slice(0,3))<130)} badge=${ink(r,p=>rgb(p)===0xff00ff)} at-start=${Math.abs(box(view.dom.querySelector('.cm-tooltip-autocomplete')).left-view.coordsAtPos(0).left)<4}`);
  },finish
}; await wait;view.destroy();globalThis.nativeSupport=output;
