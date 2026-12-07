import {EditorState, StateEffect, StateField} from '@codemirror/state';
import {Decoration, EditorView, WidgetType} from '@codemirror/view';
const counts = {mount:0,update:0,drop:0,click:0};
class Chip extends WidgetType {
    constructor(name) { super(); this.name=name; }
    eq(other) {return this.name===other.name;}
    toDOM() {
        counts.mount++;
        const e=document.createElement('span'); e.setAttribute('role','button'); e.setAttribute('aria-label',this.name);
        e.style.cssText='display:inline-block;width:24px;height:14px;background:#167d52';
        e.onmousedown=ev=>ev.preventDefault(); e.onclick=()=>counts.click++;
        return e;
    }
    updateDOM(e) { counts.update++; e.setAttribute('aria-label',this.name); return true; }
    destroy() { counts.drop++; }
}
class Spacer extends WidgetType {
    get estimatedHeight(){return 61;}
    toDOM(){const e=document.createElement('div');e.style.height='61px';return e;}
}
const height=StateEffect.define(),change=StateEffect.define();
const chip=(name,at)=>Decoration.set([Decoration.widget({widget:new Chip(name),side:-1}).range(at)]);
const chips=StateField.define({
    create:s=>chip('Inspect row',s.doc.line(240).from+1),
    update(old,tr) {
        let next=old.map(tr.changes);
        for(const e of tr.effects) if(e.is(change)) next=e.value?chip(e.value,next.iter().from):Decoration.none;
        for(const e of tr.effects) if(e.is(height)) next=next.update(e.value?{add:[Decoration.widget({widget:new Spacer(),block:true,side:-1}).range(tr.newDoc.line(140).from)]}:{filter:(_,__,d)=>!d.spec.block});
        return next;
    },provide:f=>EditorView.decorations.from(f),
});
document.body.style.margin='0';
const view=new EditorView({parent:document.body,state:EditorState.create({doc:Array.from({length:480},(_,i)=>`r${i}`).join('\n'),extensions:[chips,EditorView.lineWrapping,EditorView.theme({
    '&':{width:'128px'},'.cm-content':{padding:'0'},'.cm-line':{padding:'0'},'.cm-scroller':{height:'104px',overflow:'auto',scrollbarWidth:'none',font:'16px/24px "DejaVu Sans Mono"'},
})]})}); view.focus();
let mapped=false, oldY, oldScroll;
const at=()=>view.state.doc.line(mapped?243:240).from;
const out=[]; let done; const finished=new Promise(r=>done=r);
globalThis.scene={
    reveal(end){view.dispatch({effects:EditorView.scrollIntoView(end?view.state.doc.length:at(),{y:end?'end':'start',yMargin:12})});},
    edit(){view.dispatch({changes:{from:0,insert:'🐾\na\nb\n'}});mapped=true;},
    resize(tall){view.dispatch({effects:height.of(tall)});},
    change(name){view.dispatch({effects:change.of(name)});},
    point(){const r=view.dom.querySelector('[role=button]').getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2];},
    sample(phase,button){
        const y=view.coordsForChar(at())?.top;
        if(phase==='near'){oldY=y;oldScroll=view.scrollDOM.scrollTop;}
        out.push(`${phase} gap=${view.coordsForChar(view.state.doc.line(100).from)===null} row=${y!=null} chip=${button??'-'} mount=${counts.mount} update=${counts.update} drop=${counts.drop} clicks=${counts.click} head=${view.state.selection.main.head}`);
        if(['mapped','tall','short'].includes(phase)) {
            out.push(`anchor dy=${y-oldY} scroll=${view.scrollDOM.scrollTop-oldScroll}`);
            oldY=y;oldScroll=view.scrollDOM.scrollTop;
        }
    },
    text(){view.setState(EditorState.create({doc:'p🐾ב\nx\uD800z',selection:{anchor:1,head:3}}));view.focus();},
    select(){const a=view.domAtPos(4), h=view.domAtPos(7);document.getSelection().setBaseAndExtent(a.node,a.offset,h.node,h.offset);view.observer.flush();},
    selection(){const s=view.state.selection.main;return [s.anchor,s.head,view.state.doc.line(2).text.charCodeAt(1)];},
    record(line){out.push(line);},done,
};
await finished; globalThis.nativeSupport=out; view.destroy();
