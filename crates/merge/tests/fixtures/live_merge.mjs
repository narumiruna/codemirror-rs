// Use capture_browser_fixture.mjs with capture_static_browser_driver.mjs (real frames).
import * as merge from '@codemirror/merge';
import {ChangeSet, Compartment, EditorState, StateField} from '@codemirror/state';
import {syntaxHighlighting} from '@codemirror/language';
import {jsonLanguage} from '@codemirror/lang-json';
import {oneDarkHighlightStyle} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const rows = [];
const record = (event, ...values) => rows.push([event, ...values].join('\t'));
const frames = async () => { for (let i = 0; i < 5; i++) await new Promise(requestAnimationFrame); };
record('exports', Object.keys(merge).sort().join(','));
const ordinary = new EditorView({parent: document.body});
record('plain', merge.getChunks(ordinary.state) === null, merge.mergeViewSiblings(ordinary) === null);
const outcome = f => {try {return String(f());} catch(e) {return e.name;}};
record('plain-commands',outcome(()=>merge.getOriginalDoc(ordinary.state)),outcome(()=>merge.acceptChunk(ordinary)),outcome(()=>merge.rejectChunk(ordinary)),merge.goToNextChunk(ordinary),merge.goToPreviousChunk(ordinary));
ordinary.destroy();
const style = document.body.appendChild(document.createElement('style'));
style.textContent = `body {margin:0} .cm-mergeView, .cm-editor {font:16px/20px monospace}
.cm-mergeView {height:100px; overflow:auto; overflow-anchor:none}
.cm-mergeViewEditor {flex:none!important; width:10.5ch!important}
.cm-editor .cm-scroller {font:inherit} .cm-editor .cm-content {padding:0}
.cm-editor .cm-line {padding:0}`;
const tail = Array.from({length:24}, (_,i) => `row${i}`);
const a = ['A'.repeat(24), 'shared', ...tail];
const b = ['B', 'shared', ...tail];
a[17] = 'OLD'; b[17] = 'NEW';
const pane = lines => ({doc:lines.join('\n'), extensions:EditorView.lineWrapping});
const pair = new merge.MergeView({parent:document.body, a:pane(a), b:pane(b), gutter:false, revertControls:'a-to-b'});
record('pair', ...[pair.a,pair.b].map(v => merge.getChunks(v.state).side), ...[pair.a,pair.b].map(v => {
    const s = merge.mergeViewSiblings(v); return s.a === pair.a && s.b === pair.b;
}));
function report(event, text) {
    const rect = node => node.getBoundingClientRect();
    const y = v => {
        const lines = [...v.contentDOM.querySelectorAll('.cm-line')];
        const node = lines.find(n => n.textContent === text);
        if (!node) throw Error(`${event} top=${pair.dom.scrollTop} ${lines[0]?.textContent}..${lines.at(-1)?.textContent}; ${rows.join('; ')}`);
        return rect(node).top - rect(pair.dom).top;
    };
    record(event, pair.dom.scrollTop, y(pair.a), y(pair.b), [...pair.dom.querySelectorAll('[data-chunk]')].filter(n=>rect(n).bottom>rect(pair.dom).top && rect(n).top<rect(pair.dom).bottom).map(n=>n.dataset.chunk).join(',') || '-');
}
await frames(); report('start', 'shared');
pair.dom.scrollTop = 20; await frames(); report('down', 'shared');
const replaceFirst = (v, text) => v.dispatch({changes:{from:0,to:v.state.doc.line(1).to,insert:text}});
replaceFirst(pair.b, 'B'.repeat(55)); await frames(); report('edit-b', 'shared');
pair.dom.scrollTop = 380; await frames(); report('far', 'row14');
replaceFirst(pair.a, 'A'.repeat(75)); await frames(); report('edit-a-far', 'row14');
pair.dom.scrollTop = 0; await frames(); report('return', 'shared');
pair.destroy();

// The two editor origins can differ, even with a single scroll container.
for (const offsetSide of ['a','b']) {
    const p = new merge.MergeView({parent:document.body, a:pane(['A'.repeat(24),'shared','end']), b:pane(['B','shared','end']), gutter:false});
    p[offsetSide].dom.style.marginTop='12px'; await frames();
    const origin = p.dom.getBoundingClientRect().top;
    record('offset-'+offsetSide,...[p.a,p.b].flatMap(v=>[v.documentTop-origin,v.contentHeight,v.contentDOM.querySelectorAll('.cm-line')[1].getBoundingClientRect().top-origin]));
    p.destroy();
}
// Do not render the far widget before changing the original above it. Its
// decoration captured the old chunk; toDOM reads the live original lazily.
const lines = Array.from({length:260}, (_,i)=>`common line ${i}`);
const orig = [...lines]; orig[180] = 'OLD-180'; lines[180] = 'NEW-180';
const u = new EditorView({parent:document.body, doc:lines.join('\n'), extensions:[
    EditorView.theme({'&':{height:'100px'},'.cm-scroller':{overflow:'auto'}}),
    merge.unifiedMergeView({original:orig.join('\n'),mergeControls:null,highlightChanges:null,gutter:null}),
]});
const scroll = async top => {u.scrollDOM.scrollTop = top; await frames();};
const editOriginal = (from,to,insert) => {
    const doc = merge.getOriginalDoc(u.state);
    u.dispatch({effects:merge.originalDocChangeEffect(u.state,ChangeSet.of({from,to,insert},doc.length))});
};
let previous;
const widgets = () => [...u.contentDOM.querySelectorAll('.cm-deletedChunk')];
function snapshot(name) {
    const w = widgets().find(w => u.posAtDOM(w) > 1500);
    record(name, w ? u.posAtDOM(w) : '-', w ? JSON.stringify([...w.querySelectorAll('del')].map(n=>n.textContent)) : '-',
        w ? [...w.querySelectorAll('button')].map(n=>n.name).join(',') : '-', !!w && w === previous);
    if (w) previous = w;
}
await frames(); record('unified',merge.getChunks(u.state).side,merge.mergeViewSiblings(u) === null,!!u.dom.querySelector('.cm-changeGutter'));
snapshot('unseen'); editOriginal(0,0,'+'); await scroll(3600); snapshot('first-show');
await scroll(0); snapshot('away');
u.dispatch({changes:{from:0,insert:'prefix\n'}}); await frames(); await scroll(3600); snapshot('remount');
await scroll(0); snapshot('away-again'); const pos = merge.getOriginalDoc(u.state).line(181); editOriginal(pos.from,pos.to,'REBUILT');
await frames(); await scroll(3600); snapshot('rebuilt');
u.destroy();
const quiet = new EditorView({parent:document.body, doc:'prefix cat suffix', extensions:merge.unifiedMergeView({original:'prefix dog suffix',mergeControls:false,gutter:false,allowInlineDiffs:true,highlightChanges:false})});
await frames(); record('configured', !!quiet.dom.querySelector('.cm-changeGutter'), !!quiet.dom.querySelector('.cm-deletedChunk button'), quiet.dom.querySelectorAll('.cm-deletedLine').length, quiet.dom.querySelector('del.cm-deletedText')?.textContent);
quiet.destroy();
const units = s => Array.from({length:s.length},(_,i)=>s.charCodeAt(i));
for (const flag of [null,false]) {
    const v = new EditorView({parent:document.body, doc:'different', extensions:merge.unifiedMergeView({
        original:'a\rb\r\nc\ud800\n', highlightChanges:flag, gutter:flag, mergeControls:flag,
    })});
    await frames();
    const has = cls => !!v.dom.querySelector(cls);
    record(`options-${flag}`, JSON.stringify(merge.getOriginalDoc(v.state).toJSON().map(units)),
        has('.cm-deletedChunk .cm-deletedText'),has('.cm-changeGutter'),has('.cm-deletedChunk button'));
    v.destroy();
}
// The long row starts outside both render viewports. A block query must not mount it.
const docRows = Array.from({length:450}, (_, i) => String(i).padStart(3,'0'));
const va = [...docRows]; va[150] = 'X'.repeat(55);
const virtual = new merge.MergeView({parent:document.body, a:pane(va), b:pane(docRows), gutter:false});
virtual.b.dom.parentNode.style.setProperty('width','20.5ch','important');
const geometry = name => {
    const views = [virtual.a,virtual.b];
    record(name, virtual.dom.scrollTop, ...views.flatMap(v => {
        const n = v.state.doc.toString().split('\n').indexOf('151');
        const long = v.state.doc.line(n), next = v.state.doc.line(n+1);
        const block = v.lineBlockAt(long.from);
        const dom = [...v.contentDOM.querySelectorAll('.cm-line')].find(l=>l.textContent===next.text);
        return [block.height, !!dom, dom ? dom.getBoundingClientRect().top - virtual.dom.getBoundingClientRect().top : '-'];
    }));
};
await frames(); geometry('virtual-cold');
virtual.dom.scrollTop = 3040; await frames(); geometry('virtual-measured');
virtual.a.focus(); await frames();
virtual.a.dispatch({changes:{from:0,insert:'new\nnew\n'}}); await frames(); geometry('virtual-focused');
virtual.a.contentDOM.blur(); virtual.a.dispatch({changes:{from:0,insert:'new\n'}}); await frames(); geometry('virtual-blurred');
virtual.dom.scrollTop = 0; await frames(); geometry('virtual-retained'); virtual.destroy();

// An unknown run is estimated as a gap, not as individually wrapped rows.
const dense = Array(450).fill('12345678');
const g = new merge.MergeView({parent:document.body,a:pane(dense),b:pane(dense),gutter:false});
g.b.dom.parentNode.style.setProperty('width','20.5ch','important'); await frames();
for (const [label,v] of [['a',g.a],['b',g.b]]) {
    const target=v.state.doc.line(200), block=v.lineBlockAt(target.from);
    record('estimate-'+label,v.state.doc.lineAt(v.viewport.to).number,Math.round(block.height*1000),Math.round(block.top*1000),v.contentHeight);
}
g.destroy();

// Delete through a collapse boundary. The prefix and replacement widget now
// share one logical line block, with distinct measured heights.
style.textContent+=' .cm-editor .cm-collapsedLines {box-sizing:border-box; height:32px; padding:0; border:0}';
const partial = new merge.MergeView({parent:document.body,a:pane(['before','old','context','base','last']),b:pane(['before','new','context','base','last']),collapseUnchanged:{minSize:1,margin:1},gutter:false});
await frames(); split('split-initial'); partial.b.dispatch({changes:{from:1,to:partial.b.state.doc.line(4).from+1}}); await frames();
function split(name) {
    const v=partial.b, widget=v.contentDOM.querySelector('.cm-collapsedLines');
    record(name,v.state.doc.toString().replaceAll('\n','|'),widget ? v.posAtDOM(widget) : '-',v.lineBlockAt(0).height,
        ...[partial.a,partial.b].map(view=>view.contentHeight),widget ? widget.getBoundingClientRect().top-v.documentTop : '-');
}
split('split-collapsed'); partial.reconfigure({}); await frames(); split('split-remeasured'); partial.b.contentDOM.querySelector('.cm-collapsedLines').click(); await frames(); split('split-expanded');partial.destroy();

// The highlighter belongs to the state that created the decoration. Removing
// the layer before first mount does not change the old factory's captured state.
const styles=new Compartment(), originalSyntax=[...orig], draftSyntax=[...lines];
originalSyntax[180]='"value"'; draftSyntax[180]='null';
const syntaxView=new EditorView({parent:document.body,doc:draftSyntax.join('\n'),extensions:[jsonLanguage,styles.of(syntaxHighlighting(oneDarkHighlightStyle)),EditorView.theme({'&':{height:'100px'},'.cm-scroller':{overflow:'auto'}}),merge.unifiedMergeView({original:originalSyntax.join('\n')})]});
await frames(); syntaxView.dispatch({effects:styles.reconfigure([])});syntaxView.scrollDOM.scrollTop=3600; await frames();
let oldBody;
function syntaxBody(name){const b=syntaxView.contentDOM.querySelector('.cm-deletedChunk'),node=b.querySelector('del span') || b.querySelector('del');record(name,node.textContent,getComputedStyle(node).color,b===oldBody);oldBody=b;}
syntaxBody('syntax-captured');syntaxView.scrollDOM.scrollTop=0;await frames();syntaxView.scrollDOM.scrollTop=3600;await frames();syntaxBody('syntax-remount');
const original=merge.getOriginalDoc(syntaxView.state),range=original.line(181);syntaxView.dispatch({effects:merge.originalDocChangeEffect(syntaxView.state,ChangeSet.of({from:range.from,to:range.to,insert:'"fresh"'},original.length))});await frames();syntaxBody('syntax-rebuilt');syntaxView.destroy();

// Custom factories return real elements. Keep the callback, not the first anchor.
const made = [], calls = [];
const custom = new EditorView({parent:document.body, doc:lines.join('\n'), extensions:[
    EditorView.theme({'&':{height:'100px'},'.cm-scroller':{overflow:'auto'}}),
    merge.unifiedMergeView({original:orig.join('\n'), mergeControls:(kind, run) => {
        const node = document.createElement('button'); node.textContent = kind;
        node.onclick = run; made.push(node); calls.push(kind); return node;
    }}),
]});
await frames(); record('custom-cold',made.length);
custom.scrollDOM.scrollTop=3600; await frames();
const [accept,reject] = made;
record('custom-mount',calls.join(','),accept.isConnected,reject.isConnected);
custom.scrollDOM.scrollTop=0; await frames();
const staleEvent = new MouseEvent('click',{cancelable:true}); let stale;
try { reject.onclick(staleEvent); stale='ok'; } catch (e) { stale=e.name; }
record('custom-away',accept.isConnected,stale,staleEvent.defaultPrevented,merge.getChunks(custom.state).chunks.length);
custom.dispatch({changes:{from:0,insert:'prefix\n'}}); await frames();
custom.scrollDOM.scrollTop=3600; await frames();
record('custom-remap',made.length,custom.posAtDOM(accept.closest('.cm-deletedChunk')),reject.isConnected);
const press = node => !node.dispatchEvent(new MouseEvent('click',{cancelable:true,bubbles:true}));
record('custom-reject',press(reject),custom.state.doc.line(182).text,merge.getChunks(custom.state).chunks.length);
custom.scrollDOM.scrollTop=0; await frames();
record('custom-accept',press(made.find(n=>n.isConnected && n.textContent==='accept')),merge.getOriginalDoc(custom.state).line(1).text,merge.getChunks(custom.state).chunks.length);
custom.destroy(); record('custom-destroy',made.some(n=>n.isConnected));
let gapCalls=0;const gapView=new EditorView({parent:document.body,doc:'tail',extensions:merge.unifiedMergeView({original:'deleted\n'.repeat(2005)+'tail',mergeControls:(name,fn)=>{gapCalls++;const button=document.createElement('button');button.textContent=name;button.onclick=fn;return button;}})});
await frames();const gapBody=gapView.contentDOM.querySelector('.cm-deletedChunk'),gapButton=gapBody.querySelector('button');gapBody.querySelector('.cm-collapsedLines').click();await frames();
record('custom-gap',gapCalls,gapBody.querySelector('button')===gapButton,gapBody.querySelectorAll('del').length,!!gapBody.querySelector('.cm-collapsedLines'));gapView.destroy();

let revertCalls = 0;
const render = () => { revertCalls++; const n=document.createElement('button'); n.appendChild(document.createElement('span')); return n; };
const r = new merge.MergeView({parent:document.body,a:{doc:'A'},b:{doc:'B'},revertControls:'a-to-b',renderRevertControl:render});
const button = () => r.dom.querySelector('[data-chunk]');
await frames(); const first = button();
r.reconfigure({orientation:'a-b',highlightChanges:false}); await frames();
record('revert-retain',revertCalls,button()===first,!!r.dom.querySelector('.cm-changedText'),!!r.dom.querySelector('.cm-changeGutter'));
r.reconfigure({orientation:'b-a',gutter:false}); await frames();
record('revert-flip',revertCalls,first.isConnected,!!r.dom.querySelector('.cm-changeGutter'));
r.reconfigure({renderRevertControl:render}); await frames();
record('revert-render-reset',revertCalls);
const down = node => !node.dispatchEvent(new MouseEvent('mousedown',{bubbles:true,cancelable:true}));
record('revert-activate',down(first.firstChild),down(button().firstChild),r.b.state.doc.toString()); r.destroy();

const pad='0123456789\n'.repeat(250), left='\ud800X\n'+pad+'L', right='\ud800Y\n'+pad+'R';
const d = new merge.MergeView({parent:document.body,a:{doc:left},b:{doc:right}});
const peerState=d.a.state,old=merge.getChunks(peerState).chunks, observed=[];
const override=(a,b)=>{observed.push([a.length,b.length,a.charCodeAt(0),b.charCodeAt(0)]);return [new merge.Change(0,a.length,0,b.length)];};
d.reconfigure({diffConfig:{override,timeout:1,scanLimit:0}}); d.b.dispatch({selection:{anchor:1}});
record('diff-lazy',observed.length,merge.getChunks(d.b.state).chunks===old);
d.b.dispatch({changes:{from:1,to:2,insert:'\udc00'}});
const changed=merge.getChunks(d.b.state).chunks;
record('peer-publication',d.a.state===peerState,merge.getChunks(peerState).chunks===old,merge.getChunks(d.a.state).chunks===changed);
record('diff-window',JSON.stringify(observed),changed[0].changes[0].toB,changed.at(-1).changes===old.at(-1).changes);
d.reconfigure({diffConfig:{timeout:0}}); d.a.dispatch({changes:{from:1,to:2,insert:'\udc00'}});
record('diff-reset',observed.length,merge.getChunks(d.a.state).chunks.length,merge.getChunks(d.a.state).chunks.at(-1).changes===old.at(-1).changes);
d.destroy();
// Cross the deadline during a normal edit-window search. Do not measure CPU speed.
const timeText = c => c.repeat(100)+'-----'+c.repeat(100);
const timed = new merge.MergeView({parent:document.body,a:{doc:timeText('a')},b:{doc:'same'}});
const second = new merge.MergeView({parent:document.body,a:{doc:'A'},b:{doc:'B'},diffConfig:{override:(a,b)=>[new merge.Change(0,a.length,0,b.length)]}});
for (const [label,timeout] of [['expired',5],['removed',0]]) {
    timed.reconfigure({diffConfig:{timeout}});
    const real=Date.now; let tick=1000;
    try {Date.now=()=>tick+=10;timed.b.dispatch({changes:{from:0,to:timed.b.state.doc.length,insert:timeText(label==='expired'?'b':'c')}});} finally {Date.now=real;}
    const ch=merge.getChunks(timed.a.state).chunks[0]; record('timeout-'+label,ch.precise,ch.changes.length);
    const saved=merge.getChunks(timed.a.state).chunks;
    second.b.dispatch({changes:{from:1,insert:'!'}});
    record('order-'+label,merge.getChunks(second.b.state).chunks[0].precise,merge.getChunks(timed.a.state).chunks===saved);
    if (label==='expired') {
        // JS overrides inherit the last search's module-global precision flag.
        const doc=timed.a.state.doc;
        record('override-after-timeout',merge.Chunk.build(doc,doc,{override:()=>[new merge.Change(0,1,0,1)]})[0].precise);
    }
}
timed.destroy();second.destroy();
// Replay absolute deadline edges and the depth-64 polling interval without
// depending on machine speed. An override observes the last precision flag.
for (const [name,a,b,ticks,extra] of [
    ['equal','q','q',[100],{}], ['contained','q','xxxxq',[100,999],{}],
    ['override','A','B',[],{override:()=>[]}],
    ['at-limit',timeText('a'),timeText('b'),[100,105],{}],
    ['at-depth64',timeText('a'),timeText('b'),[100,105,105,106],{}],
    ['wrapped-limit',timeText('a'),timeText('b'),[100],{scanLimit:2**32}],
]) {
    const real=Date.now; let reads=0, changes;
    try {Date.now=()=>ticks[Math.min(reads++,ticks.length-1)];changes=merge.diff(a,b,{timeout:5,...extra});} finally {Date.now=real;}
    const doc=EditorState.create({doc:'x'}).doc;
    record('clock-'+name,reads,JSON.stringify(changes.map(c=>[c.fromA,c.toA,c.fromB,c.toB])),merge.Chunk.build(doc,doc,{override:()=>[new merge.Change(0,1,0,1)]})[0].precise);
}
const hideCalls=[];
const partialDiff = new merge.MergeView({parent:document.body,a:{doc:'ax\nfar'},b:{doc:'by\nfar'},diffConfig:{override:(a,b)=>{hideCalls.push([a.length,b.length]);return []}}});
partialDiff.b.dispatch({changes:{from:1,insert:'!'}});const hidden=merge.getChunks(partialDiff.a.state).chunks;
partialDiff.reconfigure({diffConfig:{override:(a,b)=>[new merge.Change(0,1,0,1)]}});partialDiff.a.dispatch({changes:{from:0,to:1,insert:'z'}});
const part=merge.getChunks(partialDiff.b.state).chunks[0]; record('partial-override',JSON.stringify(hideCalls),hidden.length,part.fromA,part.toA,part.fromB,part.toB,part.changes[0].toA,part.changes[0].toB);partialDiff.destroy();
const clippedCalls=[];
const clipped=new merge.MergeView({parent:document.body,a:{doc:'A'},b:{doc:'B'.repeat(3000)},diffConfig:{override:(a,b)=>{clippedCalls.push([a.length,b.length]);return [];}}});
clipped.b.dispatch({changes:{from:1500,insert:'!'}});record('clipped-override',JSON.stringify(clippedCalls),merge.getChunks(clipped.b.state).chunks.length);clipped.destroy();
const outside=merge.presentableDiff('abc','X',{override:()=>[new merge.Change(1,2,0,1)]})[0];record('outside-display',outside.fromB,outside.toB);
const hard=c=>c.repeat(300)+'------'+c.repeat(300);
for(const [name,config] of [['standalone-limit',undefined],['editor-limit',{scanLimit:500}]]) record(name,merge.diff(hard('a'),hard('b'),config).length,merge.presentableDiff(hard('a'),hard('b'),config).length);
// The shared island is shorter than a coarse seed. A separate work budget
// must not silently change standalone results when the user supplied no limit.
const longSearch = c => c.repeat(1400)+'-----'+c.repeat(1400);
const longDoc = c => EditorState.create({doc:longSearch(c)}).doc;
const longChunk=merge.Chunk.build(longDoc('a'),longDoc('b'))[0];
record('standalone-long',JSON.stringify(merge.diff(longSearch('a'),longSearch('b')).map(c=>[c.fromA,c.toA,c.fromB,c.toB])),longChunk.precise,longChunk.changes.length);
const invalid=new merge.Change(7,2,-1,99), unchecked=new merge.Chunk([invalid],9,2,1,0);
record('unchecked',unchecked.fromA,unchecked.toA,unchecked.endA,merge.diff('A','B',{override:()=>[]}).length);
const single=new EditorView({parent:document.body,doc:'draft',extensions:merge.unifiedMergeView({original:'old'})});
record('one-navigation',merge.goToNextChunk(single),merge.goToPreviousChunk(single));
single.destroy();
// Public updateOriginalDoc can supply a document not produced by the changes.
const collapsedPair=new merge.MergeView({parent:document.body,a:pane(docRows),b:pane(docRows),collapseUnchanged:{minSize:1,margin:1}});await frames();const singleGap=collapsedPair.b.dom.querySelector('.cm-collapsedLines');collapsedPair.b.dispatch({effects:merge.uncollapseUnchanged.of(collapsedPair.b.posAtDOM(singleGap))});await frames();record('single-pane-effect',...[collapsedPair.a,collapsedPair.b].map(v=>!!v.dom.querySelector('.cm-collapsedLines')));collapsedPair.destroy();
const rawEffect = new EditorView({parent:document.body,doc:'same',extensions:merge.unifiedMergeView({original:'same'})});
rawEffect.dispatch({effects:merge.updateOriginalDoc.of({doc:rawEffect.state.toText('different'),changes:ChangeSet.empty(4)})});
record('raw-effect',merge.getOriginalDoc(rawEffect.state).toString(),merge.getChunks(rawEffect.state).chunks.length);
const rawDoc=merge.getOriginalDoc(rawEffect.state), payload=ChangeSet.of({from:0,to:1,insert:'Q'},rawDoc.length);
rawEffect.dispatch({effects:merge.updateOriginalDoc.of({doc:rawEffect.state.toText('Different'),changes:payload})});
record('inconsistent-effect',merge.getOriginalDoc(rawEffect.state).toString(),merge.getChunks(rawEffect.state).chunks.length);rawEffect.destroy();
// Two views can start with exactly the same unified state (and change lists).
let sharedCalls=0;const owner=new EditorView({parent:document.body,doc:'B',extensions:merge.unifiedMergeView({original:'A',mergeControls:(kind,fn)=>{sharedCalls++;const el=document.createElement('button');el.onclick=fn;return el;}})});
await frames();const sharedBody=owner.contentDOM.querySelector('.cm-deletedChunk');const clone=new EditorView({parent:document.body,state:owner.state});
record('shared-widget',sharedCalls,owner.contentDOM.contains(sharedBody),clone.contentDOM.contains(sharedBody));
record('shared-callback',outcome(()=>press(sharedBody.querySelectorAll('button')[1])),owner.state.doc.toString(),clone.state.doc.toString());clone.destroy();owner.destroy();
// An explicitly invoked stale handler still uses posAtDOM in JS. With changed
// chunks at both document edges either possible disconnected-node bias can act.
const allEdges=[...orig], draftEdges=[...lines];allEdges[0]='HEAD-A';draftEdges[0]='HEAD-B';allEdges[259]='TAIL-A';draftEdges[259]='TAIL-B';
const actions=new Map();
const edge=new EditorView({parent:document.body,doc:draftEdges.join('\n'),extensions:[EditorView.theme({'&':{height:'100px'},'.cm-scroller':{overflow:'auto'}}),merge.unifiedMergeView({original:allEdges.join('\n'),mergeControls:(type,fn)=>{const el=document.createElement('button');if(type==='reject')actions.set(el,fn);return el;}})]});
await frames();edge.scrollDOM.scrollTop=3600;await frames();const [detached,run]=[...actions].find(([el])=>el.isConnected&&edge.posAtDOM(el.closest('.cm-deletedChunk'))>1500);
edge.scrollDOM.scrollTop=0;await frames();const before=merge.getChunks(edge.state).chunks.length;run(new Event('x',{cancelable:true}));
record('detached-edge',detached.isConnected,before,merge.getChunks(edge.state).chunks.length,edge.state.doc.line(181).text);
record('detached-result',edge.state.doc.line(1).text,edge.state.doc.line(260).text);edge.destroy();
const malformed = [String.fromCharCode(0xdc00,97,0xdc00),String.fromCharCode(97,0xdc00,0xd800,0xdc00)];
const bounds = c => [c.fromA,c.toA,c.fromB,c.toB];
record('signed-tail',...[merge.diff,merge.presentableDiff].map(f=>JSON.stringify(f(...malformed).map(bounds))));
const queryPair = new merge.MergeView({a:{doc:'a\nkeep'},b:{doc:'b\nkeep'}});
record('paired-actions',...['acceptChunk','rejectChunk'].flatMap(k=>[0,5].map(pos=>outcome(()=>merge[k](queryPair.a,pos)))));
queryPair.destroy();
// Compare array, chunk, and relative-change identities separately.
const identityDoc = x => 'head-'+x+'\n' + 'keep\n'.repeat(410) + 'tail-'+x;
let journal=[], livePeers=[];
const paneWithLog = (doc, side) => ({doc, extensions:EditorView.updateListener.of(u=>{
    if (u.transactions.length) {
        journal.push([side,u.transactions.length,...u.transactions.map(t=>merge.getChunks(t.state).chunks===merge.getChunks(t.startState).chunks)]);
        const views=merge.mergeViewSiblings(u.view);
        livePeers.push([views[side].state===u.state,merge.getChunks(views.a.state).chunks===merge.getChunks(views.b.state).chunks]);
    }
})});
const identityPair = new merge.MergeView({a:paneWithLog(identityDoc('A'),'a'),b:paneWithLog(identityDoc('B'),'b')});
const oldArray=identityPair.chunks;
identityPair.b.dispatch({changes:{from:0,to:1,insert:'D'}});const steady=identityPair.chunks;
identityPair.a.dispatch({changes:{from:0,insert:'!'}});const moved=identityPair.chunks;
record('stock-publication',JSON.stringify(journal),merge.getChunks(identityPair.a.state).chunks===moved,merge.getChunks(identityPair.b.state).chunks===moved);
record('live-peer-during-update',JSON.stringify(livePeers));
record('retained-object',steady.at(-1)===oldArray.at(-1),moved.at(-1)===steady.at(-1),moved.at(-1).changes===steady.at(-1).changes,moved.at(-1).fromA-steady.at(-1).fromA);
const docA=identityPair.a.state.doc,docB=identityPair.b.state.doc;
record('empty-update',merge.Chunk.updateA(moved,docA,docB,ChangeSet.empty(docA.length))===moved);identityPair.destroy();
// A user filter can change the document in the private field publication
// transaction, after the pair has already computed its chunks for that edit.
let intercept = false;
const altered = new merge.MergeView({a:{doc:'A'}, b:{doc:'B', extensions:EditorState.transactionFilter.of(tr => intercept && !tr.docChanged && tr.effects.length ? [tr,{changes:{from:0,insert:'!'},sequential:true}] : tr)}});
const oldAltered = altered.b.state; intercept=true;
altered.b.dispatch({changes:{from:0,to:1,insert:'A'}}); intercept=false;
record('filtered-publication', altered.a.state.doc.toString(), altered.b.state.doc.toString(), altered.chunks.length, merge.getChunks(altered.b.state).chunks === altered.chunks, merge.getChunks(oldAltered).chunks.length); altered.destroy();
// A replacing filter may keep a pane's old field even though MergeView.chunks
// advanced. Capture both publication filters, update listeners and retained states.
for (const mode of ['append', 'replace', 'peer', 'reenter']) {
    let pair, armed = false, nested, log = [];
    const values = () => [pair.a.state.doc.toString(), pair.b.state.doc.toString(), pair.chunks.length,
        ...[pair.a,pair.b].map(v => merge.getChunks(v.state).chunks === pair.chunks)];
    const pane = (doc, side) => ({doc, extensions: [EditorState.transactionFilter.of(tr => {
        if (!armed || tr.docChanged || !tr.effects.length) return tr;
        log.push(['filter', side, tr.startState.doc.toString(), ...values()]);
        if (mode === 'reenter' && side === 'b') {
            nested = outcome(() => {pair.a.dispatch({selection:{anchor:1}});return pair.a.state.selection.main.head});
        }
        if (side === (mode === 'peer' ? 'a' : 'b')) {
            const spec = {changes:{from:0,insert:'!'}};
            return mode === 'replace' ? spec : [tr,spec];
        }
        return tr;
    }), EditorView.updateListener.of(u => {
        if (armed && u.transactions.length) log.push(['update',side,u.transactions.length,...values()]);
    })]});
    pair = new merge.MergeView({a:pane('A','a'),b:pane('B','b')});
    const oldA = pair.a.state, oldB = pair.b.state;
    armed = true; pair.b.dispatch({changes:{from:0,to:1,insert:'A'}}); armed = false;
    record('pair-'+mode,...values(),merge.getChunks(oldA).chunks === merge.getChunks(oldB).chunks,merge.getChunks(oldB).chunks.length);
    record('pair-'+mode+'-callbacks',JSON.stringify(log));
    if (mode === 'reenter') record('pair-nested',nested,pair.a.state.selection.main.head);
    const held = pair.b.state;
    pair.a.dispatch({changes:{from:0,insert:'?'}});
    record('pair-'+mode+'-continue',...values(),JSON.stringify(pair.chunks.map(bounds)),merge.getChunks(held).chunks.length);
    pair.destroy();
}
// The far record stays published when the filter shortens B past its start.
// The next edit uses the raw records, not a full diff of the shortened B.
{
    let armed = false;
    const p = new merge.MergeView({a:{doc:'keep\nOLD'},b:{doc:'keep\nNEW',extensions:EditorState.transactionFilter.of(tr =>
        armed && !tr.docChanged && tr.effects.length ? [tr,{changes:{from:0,to:tr.newDoc.length}}] : tr)}});
    armed=true;p.b.dispatch({changes:{from:5,to:8,insert:'LONG'}});armed=false;
    record('pair-outside',p.b.state.doc.length,JSON.stringify(p.chunks.map(bounds)),merge.getChunks(p.b.state).chunks===p.chunks);
    p.b.dispatch({changes:{from:0,insert:'keep\nOLD'}});
    record('pair-outside-recovered',p.b.state.doc.toString()===p.a.state.doc.toString(),p.chunks.length);p.destroy();
}
// Retain a far chunk even when the publication filter invalidates its bounds.
// An edit in the first 1000-unit window must not force a full rebuild.
{
    const doc = c => c+'\n'+'x\n'.repeat(1200)+c;
    let armed=false;
    const p=new merge.MergeView({a:{doc:doc('A')},b:{doc:doc('B'),extensions:EditorState.transactionFilter.of(tr =>
        armed && !tr.docChanged && tr.effects.length ? [tr,{changes:{from:tr.newDoc.length-3,to:tr.newDoc.length}}] : tr)}});
    const old=p.chunks.at(-1);armed=true;p.b.dispatch({changes:{from:0,to:1,insert:'A'}});armed=false;
    const held=p.b.state,far=p.chunks.at(-1);
    p.a.dispatch({changes:{from:0,to:1,insert:'?'}});
    record('pair-retained-window',far===old,p.chunks.at(-1)===far,far.fromB,p.b.state.doc.length,p.chunks.length,merge.getChunks(held).chunks.length);
    p.b.dispatch({changes:{from:p.b.state.doc.length,insert:'\nx\nA'}});
    record('pair-rebuilt-window',p.chunks.at(-1)===far,JSON.stringify(p.chunks.map(bounds)));p.destroy();
}
// Public line records can be generated even when a relative change is reversed.
{
    const p=new merge.MergeView({a:{doc:'#!?'},b:{doc:'?!#'},diffConfig:{override:()=>[new merge.Change(2,1,0,1)]}});
    record('pair-raw-initial',JSON.stringify(p.chunks.map(bounds)),JSON.stringify(p.chunks[0].changes.map(bounds)),merge.getChunks(p.a.state).chunks===p.chunks);p.destroy();
}
// Chromium notifies B before accepting A's publication filter. The filter
// can use a listener side effect, not just read the live editor states.
{
    let armed = false, notified = false;
    const p = new merge.MergeView({a:{doc:'A',extensions:EditorState.transactionFilter.of(tr => armed && notified && tr.effects.length ? [tr,{changes:{from:0,insert:'!'}}] : tr)},
        b:{doc:'B',extensions:EditorView.updateListener.of(u => {if (armed && u.transactions.length) notified=true})}});
    armed=true;p.b.dispatch({changes:{from:0,to:1,insert:'A'}});armed=false;
    record('pair-listener-dependent',notified,p.a.state.doc.toString(),p.b.state.doc.toString(),p.chunks.length);p.destroy();
}
// Capture every synchronous callback, including nested dispatch and failures.
for (const target of ['a','b']) for (const action of ['ordered','fail-target','fail-peer','select-self','edit-peer','listener-error']) {
    let p, armed=false, notified=false, nested=false, log=[];
    const peer=target==='a'?'b':'a';
    const snapshot=()=>[p.a,p.b].map(v=>[v.state.doc.toString(),v.state.selection.main.head,merge.getChunks(v.state).chunks===p.chunks]);
    const config=side=>({doc:side.toUpperCase(),extensions:[EditorState.transactionFilter.of(tr=>{
        if (!armed || tr.docChanged || !tr.effects.length) return tr;
        log.push(['filter',side,tr.startState.doc.toString(),snapshot(),p.chunks.length]);
        if (action===(side===target?'fail-target':'fail-peer')) throw new RangeError('publication');
        return action==='ordered' && notified && side===peer ? [tr,{changes:{from:0,insert:'!'}}] : tr;
    }),EditorView.updateListener.of(u=>{
        if (!armed || !u.transactions.length) return;
        log.push(['update',side,u.transactions.length,snapshot(),p.chunks.length]);
        if (side!==target || nested) return;
        notified=true; nested=true;
        if (action==='select-self') p[target].dispatch({selection:{anchor:1}});
        if (action==='edit-peer') p[peer].dispatch({changes:{from:0,insert:'?'}});
        if (action==='listener-error') throw new Error('listener failure');
    }),EditorView.exceptionSink.of(()=>log.push(['caught',side]))]});
    p=new merge.MergeView({a:config('a'),b:config('b')}); armed=true;
    const result=outcome(()=>{p[target].dispatch({changes:{from:0,to:1,insert:peer.toUpperCase()}});return true});
    armed=false;
    record(`dispatch-${target}-${action}`,result,JSON.stringify(log),JSON.stringify(snapshot()),p.chunks.length);
    p.destroy();
}
// Result fields run when the transaction state is first read, not when
// the user spec is filtered. A stale effect is checked before that read.
for (const mode of ['success','fail-user','fail-target','fail-peer','reenter-user','reenter-target','reenter-peer','edit-target','edit-peer']) {
    let p, armed=false, nested=false, log=[];
    const config=side=>({doc:side.toUpperCase(),extensions:[StateField.define({create:()=>0,update:(v,tr)=>{
        if (!armed) return v;
        const stage=tr.docChanged?'user':tr.effects.length?(side==='b'?'target':'peer'):'selection';
        log.push([stage,side,p.chunks.length,p.a.state.doc.toString(),p.b.state.doc.toString()]);
        if (mode==='fail-'+stage) throw new RangeError(stage);
        if (mode==='reenter-'+stage) p[side].dispatch({selection:{anchor:1}});
        if (!nested && mode==='edit-'+stage) {nested=true;p[side].dispatch({changes:{from:0,insert:'?'}});}
        return v;
    }}),EditorView.updateListener.of(u=>{if (armed) log.push(['listener',side,u.startState.selection.main.head,u.state.selection.main.head,u.transactions.length]);})]});
    p=new merge.MergeView({a:config('a'),b:config('b')});armed=true;
    const result=outcome(()=>{p.b.dispatch({changes:{from:0,to:1,insert:'A'}});return true});armed=false;
    record('field-order-'+mode,result,JSON.stringify(log),p.chunks.length,...[p.a,p.b].flatMap(v=>[v.state.doc.toString(),v.state.selection.main.head,merge.getChunks(v.state).chunks===p.chunks]));
    if (mode.startsWith('edit-')) {
        const state=()=>[p.a,p.b].map(v=>[v.state.doc.toString(),merge.getChunks(v.state).chunks===p.chunks,v.viewport.from,v.viewport.to]);
        const before=state();const again=outcome(()=>{p.a.dispatch({changes:{from:0,insert:'x'}});return true});
        record('field-continue-'+mode,JSON.stringify(before),again,JSON.stringify(state()),p.chunks.length);
    }
    p.destroy();
}
// Dispatch accepts arrays of transactions. Empty change sets are identities
// during reduction, even when the eventual view start-chain check fails.
for (const order of ['first','last']) {
    const p=new merge.MergeView({a:{doc:'A'},b:{doc:'B'}}), old=p.chunks;
    const foreign=EditorState.create({doc:'QQ'}).update({selection:{anchor:1}});
    const edit=p.b.state.update({changes:{from:0,to:1,insert:'A'}});
    const result=outcome(()=>{p.b.dispatch(order==='first'?[foreign,edit]:[edit,foreign]);return true});
    record('foreign-batch-'+order,result,p.chunks===old,JSON.stringify(p.chunks.map(bounds)),p.b.state.doc.toString(),merge.getChunks(p.b.state).chunks===old);p.destroy();
}
// Dropping the constructor's field initializer does not drop mergeConfig.
for (const skip of ['a','b']) {
    let init=true;
    const pane=side=>({doc:side.toUpperCase(),extensions:[EditorState.transactionFilter.of(tr=>init && side===skip && tr.effects.length ? {} : tr),EditorView.exceptionSink.of(()=>{})]});
    const p=new merge.MergeView({a:pane('a'),b:pane('b')}); init=false;
    const v=p[skip], held=v.state, copy=new EditorView({state:held});
    const links=editor=>{const s=merge.mergeViewSiblings(editor);return s?.[skip]===editor && s?.[skip==='a'?'b':'a']===p[skip==='a'?'b':'a'];};
    const before=[p.chunks.length,merge.getChunks(held)===null,links(v),links(copy)];
    v.dispatch({changes:{from:0,to:1,insert:skip==='a'?'B':'A'}});
    record('constructor-filter-'+skip,...before,p.chunks.length,merge.getChunks(v.state)===null,links(v),merge.getChunks(held)===null);
    copy.destroy();p.destroy();
}
// Paint configuration is accepted per pane. The next patch reads omitted
// defaults from A, not from the previous reconfigure call.
for (const skip of ['a','b']) {
    let armed=false;
    const config=side=>({doc:side.toUpperCase(),extensions:EditorState.transactionFilter.of(tr=>armed && side===skip && tr.effects.length ? {} : tr)});
    const p=new merge.MergeView({parent:document.body,a:config('a'),b:config('b')}); await frames();
    const paint=()=>[p.a,p.b].map(v=>[!!v.dom.querySelector('.cm-changedText'),!!v.dom.querySelector('.cm-changeGutter')]);
    armed=true;p.reconfigure({highlightChanges:false,gutter:false});await frames();
    const first=paint();armed=false;p.reconfigure({gutter:true});await frames();
    record('filtered-paint-'+skip,JSON.stringify(first),JSON.stringify(paint()));p.destroy();
}
// A mounted collapse on a pane that kept the old field still routes its click.
{
    let armed=false;const suffix='\nr1\nr2\nr3\nend';
    const p=new merge.MergeView({parent:document.body,collapseUnchanged:{minSize:1,margin:1},a:{doc:'A'+suffix},b:{doc:'B'+suffix,extensions:EditorState.transactionFilter.of(tr =>
        armed && !tr.docChanged && tr.effects.length ? {changes:{from:0,insert:'!'}} : tr)}});
    await frames();armed=true;p.b.dispatch({changes:{from:0,to:1,insert:'A'}});armed=false;await frames();
    const widgets=v=>[...v.contentDOM.querySelectorAll('.cm-collapsedLines')];
    const starts=()=>[p.a,p.b].map(v=>widgets(v).map(w=>v.posAtDOM(w)));
    const before=starts();widgets(p.b)[0].click();await frames();
    record('pair-split-collapse',JSON.stringify(before),JSON.stringify(starts()),merge.getChunks(p.b.state).chunks===p.chunks);p.destroy();
}
// A recursive write to the target invalidates the still-pending outer batch.
{
    let armed = false;
    const p = new merge.MergeView({a:{doc:'A'},b:{doc:'B',extensions:EditorState.transactionFilter.of(tr => {
        if (armed && tr.effects.length) {armed=false;p.b.dispatch({selection:{anchor:1}})}return tr;
    })}});
    const old = p.chunks; armed=true;
    const result = outcome(()=>{p.b.dispatch({changes:{from:0,to:1,insert:'A'}});return true});
    record('pair-recursive-target',result,p.b.state.doc.toString(),p.b.state.selection.main.head,p.chunks.length,merge.getChunks(p.b.state).chunks===old);p.destroy();
}
for (const target of ['b','a']) {
    const peer=target==='b'?'a':'b'; let armed=false, notified=false;
    const config=side=>({doc:side.toUpperCase(), extensions:side===target ? EditorView.updateListener.of(u=>{
        if (armed && u.transactions.length) notified=true;
    }) : EditorState.transactionFilter.of(tr=>armed && notified && tr.effects.length ? [tr,{changes:{from:0,insert:'!'}}] : tr)});
    const p=new merge.MergeView({parent:document.body,revertControls:`${peer}-to-${target}`,a:config('a'),b:config('b')});
    await frames(); const button=p.dom.querySelector('[data-chunk]'); armed=true;
    const handled=down(button); armed=false; await frames();
    record('ordered-control-'+target,handled,p.a.state.doc.toString(),p.b.state.doc.toString(),p.chunks.length,button.isConnected);
    p.destroy();
}
// Pointer activation goes through the publication filter. A removed control
// cannot act on the new chunk after a continuation edit.
{
    let armed = false;
    const p = new merge.MergeView({parent:document.body,revertControls:'a-to-b',a:{doc:'A'},b:{doc:'B',extensions:EditorState.transactionFilter.of(tr =>
        armed && !tr.docChanged && tr.effects.length ? [tr,{changes:{from:0,insert:'!'}}] : tr)}});
    await frames();const first=p.dom.querySelector('[data-chunk]');armed=true;const handled=down(first);armed=false;await frames();
    record('paired-control-filter',handled,p.a.state.doc.toString(),p.b.state.doc.toString(),p.chunks.length,first.isConnected);
    p.a.dispatch({changes:{from:0,insert:'?'}});await frames();
    record('paired-control-continue',down(first),down(p.dom.querySelector('[data-chunk]')),p.b.state.doc.toString(),p.chunks.length);p.destroy();
}
const draftState=EditorState.create({doc:'B',extensions:merge.unifiedMergeView({original:'LONG'})});
const inconsistent=draftState.update({effects:merge.updateOriginalDoc.of({doc:draftState.toText(''),changes:ChangeSet.empty(4)})}).state;
record('outside-original-state',merge.getOriginalDoc(inconsistent).length,merge.getChunks(inconsistent).chunks[0].endA);
// A retained chunk is data, not permission to index its old original. Compare
// an already mounted deletion, independent command branches, and a cold mount.
const outsideEffect = state => merge.updateOriginalDoc.of({doc:state.toText(''), changes:ChangeSet.empty(merge.getOriginalDoc(state).length)});
record('outside-cold-mount', outcome(() => {const v = new EditorView({state:inconsistent}); v.destroy(); return true;}));
for (const [label, prefix] of [['bof',''], ['inner','keep\n']]) {
    for (const action of ['acceptChunk', 'rejectChunk']) {
        const v = new EditorView({parent:document.body, doc:prefix+'B', extensions:merge.unifiedMergeView({original:prefix+'LONG'})});
        const old = v.state, oldArray = merge.getChunks(old).chunks, body = v.contentDOM.querySelector('.cm-deletedChunk');
        v.dispatch({effects:outsideEffect(old)});
        const mixed = v.state, field = merge.getChunks(mixed), c = field.chunks[0];
        if (action === 'acceptChunk') {
            record('outside-'+label+'-queries', merge.getOriginalDoc(mixed).length, field.side, field.chunks === oldArray, ...[c.fromA,c.endA,c.fromB,c.endB],
                v.contentDOM.querySelector('.cm-deletedChunk') === body, body.querySelector('del').textContent,
                merge.mergeViewSiblings(v) === null, merge.originalDocChangeEffect(mixed, ChangeSet.empty(0)).value.doc === merge.getOriginalDoc(mixed),
                outcome(()=>merge.originalDocChangeEffect(mixed, ChangeSet.empty(old.doc.length))),
                merge.goToNextChunk(v), v.state.selection.main.head, merge.goToPreviousChunk(v),
                merge.acceptChunk(v, mixed.doc.length+1), merge.rejectChunk(v, mixed.doc.length+1));
        }
        record('outside-'+label+'-'+action, outcome(()=>merge[action](v, prefix.length)), JSON.stringify(merge.getOriginalDoc(v.state).toString()),
            JSON.stringify(v.state.doc.toString()), merge.getChunks(v.state).chunks.length,
            merge.getOriginalDoc(old).length, merge.getOriginalDoc(mixed).length, merge.getChunks(mixed).chunks === oldArray);
        v.destroy();
    }
}
// A computed effect from a different original is also an ordinary payload.
const emptyStart = EditorState.create({extensions:merge.unifiedMergeView({original:''})});
const foreignEmpty = merge.originalDocChangeEffect(emptyStart, ChangeSet.empty(0));
const fromSaved = draftState.update({effects:foreignEmpty}).state;
record('outside-saved-empty', merge.getOriginalDoc(fromSaved) === merge.getOriginalDoc(emptyStart), merge.getChunks(fromSaved).chunks === merge.getChunks(draftState).chunks, merge.getChunks(fromSaved).chunks[0].endA);
// The description selects the update window, even when the text is longer.
const longer = inconsistent.update({effects:merge.updateOriginalDoc.of({doc:inconsistent.toText('B-invisible'), changes:ChangeSet.of({from:0,insert:'X'},0)})}).state;
record('outside-length-mismatch', merge.getOriginalDoc(longer).toString(), merge.getChunks(longer).chunks.length, merge.getOriginalDoc(inconsistent).length, merge.getChunks(inconsistent).chunks[0].endA);
const restored = fromSaved.update({effects:merge.updateOriginalDoc.of({doc:merge.getOriginalDoc(draftState),changes:ChangeSet.empty(0)})}).state;
record('outside-restored',merge.getChunks(restored).chunks === merge.getChunks(fromSaved).chunks,merge.getOriginalDoc(restored) === merge.getOriginalDoc(draftState),merge.getOriginalDoc(fromSaved).length);
// A later clipped diff window still uses its unmodified absolute offset
// when grouping lines. Reading an empty slice is legal; lineAt(500) is not.
const farBase = EditorState.create({doc:'x\n'.repeat(1500)+'B',extensions:merge.unifiedMergeView({original:'x\n'.repeat(1500)+'A'})});
const farMixed = farBase.update({effects:outsideEffect(farBase)}).state;
record('outside-update-window',outcome(()=>farMixed.update({changes:{from:1500,insert:'!'}}).state.doc.length),merge.getOriginalDoc(farMixed).length,farMixed.doc.length,merge.getChunks(farMixed).chunks === merge.getChunks(farBase).chunks);
const staleStart=EditorState.create({doc:'B',extensions:merge.unifiedMergeView({original:'A'})});
const effect=c=>merge.originalDocChangeEffect(staleStart,ChangeSet.of({from:0,to:1,insert:c},1));
const newer=staleStart.update({effects:effect('C')}).state;
record('saved-original-effect',merge.getOriginalDoc(newer.update({effects:effect('D')}).state).toString());
const filtered=new EditorView({doc:'B',extensions:[merge.unifiedMergeView({original:'A'}),EditorState.transactionFilter.of(tr=>tr.isUserEvent('revert')?[]:tr)]});
record('filtered-command',merge.rejectChunk(filtered),filtered.state.doc.toString(),merge.getChunks(filtered.state).chunks.length);filtered.destroy();
const nav=new EditorView({doc:identityDoc('B'),extensions:merge.unifiedMergeView({original:identityDoc('A')})});
record('stock-navigation',merge.goToNextChunk(nav),nav.state.selection.main.head,merge.goToPreviousChunk(nav),nav.state.selection.main.head);nav.destroy();
const identityOriginal=EditorState.create({doc:'A'}).doc;
const sharedExtension=merge.unifiedMergeView({original:identityOriginal});
const base=EditorState.create({doc:'B',extensions:sharedExtension});
const twin=EditorState.create({doc:'C',extensions:sharedExtension});
const noEdit=merge.originalDocChangeEffect(base,ChangeSet.empty(1));
record('original-identity',merge.getOriginalDoc(base)===identityOriginal,merge.getOriginalDoc(twin)===identityOriginal,noEdit.value.doc===identityOriginal);
// The pair's base paint plugin is present even when a pane drops the chunk
// initializer. Observe its construction failure through the public sink.
for (const missing of ['a', 'b']) {
    const errors = [], updates = [];
    let init = true;
    const pane = side => ({doc:side.toUpperCase(), extensions:[
        EditorState.transactionFilter.of(tr => init && side === missing ? {} : tr),
        EditorView.exceptionSink.of(e => errors.push([side, e.name])),
        EditorView.updateListener.of(u => updates.push([side, u.transactions.length])),
    ]});
    const p = new merge.MergeView({parent:document.body, a:pane('a'), b:pane('b'), revertControls:'a-to-b'});
    init = false;
    const atCreation = errors.slice(), copy = new EditorView({state:p[missing].state});
    await frames();
    const control = p.dom.querySelector('[data-chunk]');
    const frameUpdates = updates.splice(0);
    control.dispatchEvent(new MouseEvent('mousedown', {bubbles:true, cancelable:true}));
    const delivery = updates.slice();
    await frames();
    record('constructor-host-'+missing, JSON.stringify(frameUpdates), JSON.stringify(atCreation), JSON.stringify(errors), JSON.stringify(delivery),
        p.a.state.doc.toString(), p.b.state.doc.toString(), p.chunks.length, merge.getChunks(p[missing].state) === null,
        !p.dom.querySelector('[data-chunk]'));
    copy.destroy(); p.destroy();
}
// A first frame can change the result of a later copy. Dispatch from the
// measured pane's own listener, then arm B's copy filter only when the
// alignment transaction has installed a visible (possibly zero-height) block.
for (const missing of ['a', 'b']) {
    const trace = [];
    let init = true, nested = false, ready = false;
    const pane = side => ({doc:side.toUpperCase(), extensions:[
        EditorState.transactionFilter.of(tr => {
            if (init && side === missing) return {};
            if (ready && side === 'b' && tr.isUserEvent('revert')) return [tr, {changes:{from:0,insert:'!'},sequential:true}];
            return tr;
        }),
        EditorView.exceptionSink.of(e => { if (e.name !== 'RangeError') throw e; }),
        EditorView.updateListener.of(u => {
            const spacers = [...u.view.contentDOM.querySelectorAll('.cm-mergeSpacer')].map(n=>[u.view.posAtDOM(n),parseFloat(n.style.height)]);
            trace.push([side,u.transactions.length,u.geometryChanged,u.heightChanged,u.viewportChanged,u.selectionSet,spacers]);
            if (!nested && side === 'a' && !u.transactions.length) {
                nested = true;
                u.view.dispatch({selection:{anchor:1}});
            }
            if (u.transactions.length && u.heightChanged && spacers.length) ready = true;
        }),
    ]});
    const p = new merge.MergeView({parent:document.body, a:pane('a'), b:pane('b'), revertControls:'a-to-b'});
    init = false;
    if (missing === 'b') p.a.contentDOM.style.lineHeight = '40px';
    await frames();
    const frame = trace.splice(0);
    p.dom.querySelector('[data-chunk]').dispatchEvent(new MouseEvent('mousedown', {bubbles:true,cancelable:true}));
    record('frame-copy-'+missing, JSON.stringify(frame), JSON.stringify(trace), p.b.state.doc.toString(), merge.getChunks(p[missing].state) === null);
    p.destroy();
}
// Measurement listeners run outside the transaction exception sink. A failed
// listener stops its pane's delivery, not the next animation-frame callback.
{
    const trace = [];
    const failed = e => { if (e.error?.message === 'frame failure') { trace.push('window'); e.preventDefault(); } };
    window.addEventListener('error', failed);
    const pane = side => ({doc:side, extensions:[
        EditorView.exceptionSink.of(() => trace.push('sink')),
        EditorView.updateListener.of(u => { trace.push(side+u.transactions.length); if (side === 'a' && !u.transactions.length) throw Error('frame failure'); }),
        EditorView.updateListener.of(u => trace.push('next-'+side+u.transactions.length)),
    ]});
    const p = new merge.MergeView({parent:document.body,a:pane('a'),b:pane('b')});
    await frames();
    record('frame-listener-error',trace.join(','));
    p.destroy(); window.removeEventListener('error', failed);
}
// A mapped EOF widget changes the height flag for edits on its own line,
// not for edits on an earlier line that only shift its anchor.
{
    const trace = [], replay = [];
    let saved, recording = false;
    const p = new merge.MergeView({parent:document.body, a:{doc:'common\nA', extensions:EditorView.updateListener.of(u => {
        const spacer = u.view.contentDOM.querySelector('.cm-mergeSpacer');
        if (!saved && spacer && u.transactions.length) saved = u.transactions[0].effects[0];
        if (recording) replay.push([u.heightChanged,u.view.posAtDOM(spacer)]);
        else if (u.docChanged) trace.push([u.heightChanged, u.view.posAtDOM(spacer)]);
    })}, b:{doc:'common\nB'}});
    await frames();
    recording = true;
    p.a.dispatch({effects:saved});
    p.a.dispatch({effects:saved}, {changes:{from:0,insert:'!'},sequential:true});
    record('replayed-spacer-frame',JSON.stringify(replay));
    p.a.dispatch({changes:{from:0,to:1}});
    recording = false;
    const edit = (from,to,insert) => p.a.dispatch({changes:{from,to,insert}});
    edit(0,1,'x'); edit(0,0,'!'); edit(8,9,'Z'); edit(9,9,'?');
    record('mapped-eof-frame',JSON.stringify(trace)); p.destroy();
}
globalThis.nativeSupport = rows;
