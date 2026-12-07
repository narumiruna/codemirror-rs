// Run in mounted Chrome with @codemirror/commands and @codemirror/lang-json.
import {EditorState, Transaction} from '@codemirror/state';
import {Decoration, EditorView, keymap, runScopeHandlers} from '@codemirror/view';
import {json} from '@codemirror/lang-json';
import * as c from '@codemirror/commands';
const start = {doc:'ab\ncd\nef\ngh\nij',selection:{ranges:[{anchor:9,head:11},{anchor:1,head:2}],main:0}};
const commands=Object.keys(c).filter(n=>typeof c[n]=='function'&&!['history','undoDepth','redoDepth','canUndoSelection','canRedoSelection'].includes(n));
const cases = commands.map(n=>['plain',['selectSyntaxRight',n]]);
for(const actions of [['selectCharRight','selectCharRight','selectCharLeft','selectCharLeft','selectCharLeft'],['selectGroupRight','selectGroupLeft'],['selectLineDown','selectLineUp'],['selectPageDown','selectPageUp'],['selectLineEnd','selectLineStart'],['selectCharRight','undoSelection','redoSelection']]) cases.push(['plain',['selectSyntaxRight',...actions]]);
for (const n of ['selectSyntaxRight','selectSyntaxLeft','cursorSyntaxRight','cursorSyntaxLeft','selectParentSyntax','selectMatchingBracket']) cases.push(['json',[n,n]]);
for(const config of ['atoms','rtl','scroll']) for(const actions of (config==='scroll'? [['cursorPageDown'],['cursorPageUp'],['selectPageDown','selectPageUp']]:[['selectCharRight','selectCharLeft'],['selectCharForward','selectCharBackward'],['selectGroupForward','selectGroupBackward']])) cases.push([config,['selectSyntaxRight',...actions]]);
for(const n of commands.filter(n=>/comment/i.test(n))) cases.push(['markers',[n]],['markers',['selectSyntaxRight',n]]);
for(const n of ['cursorCharRight','cursorGroupRight','cursorSubwordForward','cursorLineDown','cursorPageDown','cursorPageUp','addCursorBelow','selectCharLeft']) cases.push(['mixed',[n]]);
let clock=0; Date.now=()=>clock;
const rows=[];
for(const [config,actions] of cases) {
    let accepted, scroll=[], steps=[];
    const scrollType=EditorView.scrollIntoView(0).type;
    const bindings=actions.map((n,i)=>({key:`F${i+1}`,run:c[n]}));
    const input=config==='mixed'?{...start,selection:{ranges:[{anchor:9,head:9},{anchor:1,head:2}],main:0}}:config==='markers'?{...start,doc:'ab\nXX\nef\ngh\nij'}:config==='json'?{...start,doc:'[]\n{}\n42\n[]\n{}'}:config==='rtl'?{...start,doc:'אב\ncd\nef\ngh\nij'}:config==='scroll'?{...start,selection:{...start.selection,main:1}}:start;
    const options=config==='markers'?EditorState.languageData.of(()=>[{commentTokens:{line:'//',block:{open:'X',close:'X'}}}]):config==='json'?json():config==='rtl'?EditorView.theme({'.cm-content':{direction:'rtl'}}):config==='atoms'?EditorView.atomicRanges.of(()=>Decoration.set([Decoration.mark({}).range(0,2)])):config==='scroll'?EditorView.theme({'&':{height:'44px'},'.cm-scroller':{overflow:'auto'}}):[];
    const state=EditorState.fromJSON(input,{extensions:[options,EditorState.allowMultipleSelections.of(true),c.history(),keymap.of([...c.defaultKeymap,...bindings])]});
    const view=new EditorView({state,parent:document.body,dispatchTransactions(trs,v){scroll=trs.flatMap(t=>t.effects.filter(e=>e.is(scrollType)).map(({value:v})=>[v.range.head,v.y,v.yMargin]));accepted=trs.map(t=>[t.changes.toJSON(),!!t.selection,t.scrollIntoView,t.annotation(Transaction.userEvent)]);v.update(trs);}});
    let hits=[];
    const vertical=view.moveVertically.bind(view);
    view.moveVertically=(r,forward,distance)=>{const m=vertical(r,forward,distance); hits.push([r.head,forward,distance??null,m.head,m.assoc,m.goalColumn??null]);return m;};
    if(config==='rtl') view.coordsAtPos(0); // Flush the mounted direction before the first key.
    const rtl=view.textDirectionAt(0)!==0;
    const viewport=[view.scrollDOM.clientHeight,view.scrollDOM.scrollHeight,innerHeight,view.defaultLineHeight];
    let i=0;
    for(const name of ['moveLineUp',...actions]) {
        const event=i?{key:`F${i}`}:{key:'ArrowUp',altKey:true}; clock=1000+10*i++;accepted=[];hits=[];scroll=[];
        let bounds=null;if(config==='scroll' && name.startsWith('cursorPage')){const b=view.scrollDOM.getBoundingClientRect(),head=view.state.selection.main.head,r=view.coordsAtPos(head);if(r)bounds=[head,b.top,b.bottom,r.top,r.bottom];}
        let handled;try {handled=runScopeHandlers(view,new KeyboardEvent('keydown',event),'editor');} catch(e) {handled=e.name;}
        const sel=view.state.selection;
        steps.push([name,handled,sel.mainIndex,sel.ranges.map(r=>[r.anchor,r.head,r.assoc,r.bidiLevel,r.goalColumn??null]),accepted,hits,...(config==='scroll'?[bounds,scroll]:[])]);
    }
    rows.push(JSON.stringify({config,...(config==='rtl'?{rtl}:{}),...(config==='scroll'?{viewport}:{}),steps}));view.destroy();
}
globalThis.nativeSupport=rows;
