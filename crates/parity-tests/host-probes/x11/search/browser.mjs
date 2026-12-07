import {EditorView, keymap} from '@codemirror/view';
import {search, searchKeymap, SearchQuery, setSearchQuery, highlightSelectionMatches} from '@codemirror/search';
const view = new EditorView({parent:document.body, doc:'x אבג\nx אבג\nabcdefabcdef', extensions:[
    search({top:true}), highlightSelectionMatches(), keymap.of(searchKeymap), EditorView.lineWrapping,
    EditorView.theme({'.cm-content':{font:'20px/32px "DejaVu Sans Mono", "DejaVu Sans"',width:'77px',flex:'none'},'.cm-line':{padding:'0'}}),
]});
view.dispatch({effects:setSearchQuery.of(new SearchQuery({search:'x א|cdefab',regexp:true,caseSensitive:true}))});
view.focus();
const live=view.dom.querySelector('[aria-live=polite]');
const notices=[];
new MutationObserver(records=>{for(const r of records)for(const n of r.addedNodes)if(n.nodeType===Node.ELEMENT_NODE)notices.push(n.textContent);}).observe(live,{childList:true});
const output=[];
let finish;
const waiting=new Promise(r=>finish=r);
globalThis.searchScene={
    async sample(label,data) {
        const img=new Image(); img.src='data:image/png;base64,'+data; await img.decode();
        const c=document.createElement('canvas'); c.width=img.width; c.height=img.height;
        const ctx=c.getContext('2d');ctx.drawImage(img,0,0);
        // Find actual glyph boxes on each visual row. Sample within their
        // vertical background band, above the glyph ink. Ignore antialiasing.
        const rows=new Set(); let x;
        for(const line of view.dom.querySelectorAll('.cm-line')) {
            x=Math.round(line.getBoundingClientRect().left);
            const walk=document.createTreeWalker(line,NodeFilter.SHOW_TEXT);
            while(walk.nextNode()) {
                const r=document.createRange(); r.selectNodeContents(walk.currentNode);
                for(const rect of r.getClientRects())rows.add(Math.round(rect.top)+1);
            }
        }
        const bands=[...rows].sort((a,b)=>a-b).map(y=>{
            const colors=[];
            for(let i=0;i<82;i++) {
                const color=Array.from(ctx.getImageData(x+i,y,1,1).data.slice(0,3),v=>v.toString(16).padStart(2,'0')).join('');
                if(color!==colors.at(-1)?.[1])colors.push([i,color]);
            }
            return colors;
        });
        const focus=document.activeElement===view.contentDOM?'editor':document.activeElement.name==='search'?'find':'other';
        output.push(JSON.stringify([label,focus,label==='closed'?[]:bands,notices.splice(0)]));
    },finish,
};
await waiting;view.destroy();globalThis.nativeSupport=output;
