import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {autocompletion,startCompletion} from '@codemirror/autocomplete';

const output = [];
let view, done;
const wait = new Promise(resolve => {done = resolve});
document.body.style.margin = '0';
globalThis.placementScene = {
  open(mode) {
    view?.destroy();
    const dir=mode.startsWith('rtl')?'rtl':'ltr', centered=mode.endsWith('center'), prefix=centered?46:0;
    view = new EditorView({parent: document.body, state: EditorState.create({doc:(dir==='rtl'?'א':'m').repeat(prefix)+'אבגדהו z',selection:{anchor:prefix+4},extensions:[
      EditorView.contentAttributes.of({dir}),
      autocompletion({override:[() => ({from:prefix,filter:false,options:[{label:'one',info(){
        const mark=document.createElement('div');mark.id='info-mark';mark.style.cssText=`width:${centered?68:148}px;height:10px;background:#ab34ef`;return mark;
      }}]})]})
    ]})}); view.focus();startCompletion(view);
  },
  sample(centered) {
    const rect = selector => document.querySelector(selector).getBoundingClientRect();
    const r=rect('[role=option]'), i=rect('#info-mark');
    if(centered && Math.min(r.left,innerWidth-r.right)<i.width+20) throw Error('both sides must fit the pane');
    output.push(`placement ${r.left+r.right<innerWidth?'list-left':'list-right'} ${i.right<=r.left?'left':i.left>=r.right?'right':i.left-r.left<r.right-i.right?'inset-left':'inset-right'} ${i.top>=r.bottom?'below':'beside'}`);
  }, done
};
await wait;view.destroy();globalThis.nativeSupport=output;
