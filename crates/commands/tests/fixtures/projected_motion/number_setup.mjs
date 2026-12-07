// Use the verified codemirror archive to install the actual presets.
import {basicSetup,minimalSetup} from 'codemirror';
import {EditorState} from '@codemirror/state';
import {EditorView,runScopeHandlers} from '@codemirror/view';
import {historyField} from '@codemirror/commands';
const start={doc:'ab\ncd\nef\ngh\nij',selection:{ranges:[{anchor:9,head:11},{anchor:1,head:2}],main:0}};
const rows=[];
for(const [name,preset] of [['basic',basicSetup],['minimal',minimalSetup]]) {
    const view=new EditorView({parent:document.body,state:EditorState.fromJSON(start,{extensions:[preset,EditorState.allowMultipleSelections.of(true)]})});
    const steps=[];
    for(const event of [{key:'ArrowUp',altKey:true},{key:'Escape'},{key:'u',ctrlKey:true},{key:'z',ctrlKey:true},{key:'y',ctrlKey:true}]) {
        let handled; try {handled=runScopeHandlers(view,new KeyboardEvent('keydown',event),'editor')} catch(e) {handled=e.name;}
        steps.push({event,handled,state:view.state.toJSON({history:historyField})});
    }
    rows.push(JSON.stringify({name,start,steps}));view.destroy();
}
globalThis.nativeSupport=rows;
