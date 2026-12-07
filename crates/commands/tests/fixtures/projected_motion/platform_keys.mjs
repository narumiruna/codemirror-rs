// Reload the pinned modules in a fresh realm for each navigator.platform.
// The catalogs and the command callbacks are unmodified; no OS events are sent.
async function replay(platform) {
    Object.defineProperty(navigator, 'platform', {value:platform});
    const c = await import('@codemirror/commands');
    const {EditorState, Transaction} = await import('@codemirror/state');
    const {EditorView, keymap, runScopeHandlers} = await import('@codemirror/view');
    const meta = platform === 'MacIntel';
    const mod = meta ? 'm' : 'c';
    const result = [];
    Date.now = () => 1000; // independent realm, one history grouping clock
    for (const mode of ['installed','field','inverter']) {
        let inverted = 0, tx;
        const view = new EditorView({parent:document.body,state: EditorState.create({doc:'one two  three',
            extensions:[mode === 'installed' ? c.history() : mode === 'field' ? c.historyField : [],
                c.invertedEffects.of(() => { inverted++; return []; }),
                keymap.of([...c.defaultKeymap,...c.historyKeymap,c.indentWithTab])]}),
            dispatchTransactions(trs,v) {tx=trs.map(t => [t.changes.toJSON(),t.annotation(Transaction.userEvent),t.scrollIntoView]); v.update(trs);}});
        view.dispatch({changes:{from:0,insert:'!'},selection:{anchor:1},userEvent:'seed'});
        const steps = [];
        for (const [key,code,mods] of [['z',90,mod],['Z',90,mod+'s'],['y',89,'c'],['ArrowRight',39,'c'],
            ['ArrowRight',39,'a'],['ArrowLeft',37,'ms'],['b',66,'c'],['Tab',9,''],['Tab',9,'s']]) {
            tx = null;
            const handled = runScopeHandlers(view,new KeyboardEvent('keydown',{key,keyCode:code,ctrlKey:mods.includes('c'),
                metaKey:mods.includes('m'),altKey:mods.includes('a'),shiftKey:mods.includes('s')}),'editor');
            const s = view.state;
            steps.push({key,code,mods,handled,tx,inverted, doc:s.doc.toString(),sel:s.selection.toJSON(),
                queries:[c.undoDepth(s),c.redoDepth(s),c.canUndoSelection(s),c.canRedoSelection(s)]});
        }
        view.destroy();
        result.push(JSON.stringify({platform,mode,steps}));
    }
    // Exercise every resolved stock chord. Decline each observed callback so
    // the next binding and preventDefault behavior are visible too. The
    // separate steps above run the unmodified functions and record updates.
    const names = new Map(Object.entries(c).map(([name,value])=>[value,name]));
    const os = meta?'mac':platform==='Win32'?'win':platform.startsWith('Linux')?'linux':'key';
    const codes = {ArrowLeft:37,ArrowUp:38,ArrowRight:39,ArrowDown:40,Backspace:8,Delete:46,End:35,
        Enter:13,Escape:27,Home:36,PageDown:34,PageUp:33,Tab:9,'/':191,'[':219,']':221,'\\':220};
    for(const catalog of ['standardKeymap','defaultKeymap','emacsStyleKeymap','historyKeymap','indentWithTab']) {
        const cache=new Map(), events=new Map();
        let calls=[];
        const bindings=[c[catalog]].flat().map(b=>{
            const binding={...b}, chord=b[os]??b.key;
            for(const field of ['run','shift']) if(b[field]) {
                const fn=b[field];
                if(!cache.has(fn)) cache.set(fn,()=>{calls.push(names.get(fn));return false;});
                binding[field]=cache.get(fn);
            }
            if(chord) for(const shifted of b.shift?[false,true]:[false]) {
                const parts=chord.split('-'), base=parts.pop();
                const shift=shifted||parts.includes('Shift')||/^[A-Z]$/.test(base);
                const key=shift&&/^[a-z]$/.test(base)?base.toUpperCase():shift&&base==='\\'?'|':base;
                const mods=(parts.includes('Ctrl')||!meta&&parts.includes('Mod')?'c':'')+
                    (parts.includes('Cmd')||meta&&parts.includes('Mod')?'m':'')+(parts.includes('Alt')?'a':'')+(shift?'s':'');
                const code=codes[base]??base.toUpperCase().charCodeAt(0);
                events.set(`${key}:${mods}`,[key,code,mods]);
            }
            return binding;
        });
        const view=new EditorView({parent:document.body,extensions:[keymap.of(bindings)]});
        const routing=[];
        for(const [key,code,mods] of events.values()) {
            calls=[];
            const handled=runScopeHandlers(view,new KeyboardEvent('keydown',{key,keyCode:code,ctrlKey:mods.includes('c'),
                metaKey:mods.includes('m'),altKey:mods.includes('a'),shiftKey:mods.includes('s')}),'editor');
            routing.push([key,code,mods,calls,handled]);
        }
        view.destroy();
        result.push(JSON.stringify({platform,catalog,routing}));
    }
    return result;
}
const rows = [];
for (const platform of ['MacIntel','Win32','Linux x86_64','unknown']) {
    const frame = document.createElement('iframe');
    const ready = new Promise((resolve,reject) => {window.collect = resolve; window.fail = reject;});
    frame.srcdoc = '<!doctype html>' + document.querySelector('script[type=importmap]').outerHTML
        + `<body><script type=module>(${replay})(${JSON.stringify(platform)}).then(parent.collect,parent.fail)</script>`;
    document.body.appendChild(frame);
    rows.push(...await ready);
    frame.remove();
}
globalThis.nativeSupport = rows;
