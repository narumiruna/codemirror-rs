// node wast_xml_scroll.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'wast-xml-scroll-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {Language, syntaxTree, syntaxParserRunning} = await load('@codemirror/language');
    const {Tree, NodeProp} = await load('@lezer/common');
    Date.now = () => 1000;
    const timers = new Map();
    let sequence = 0;
    globalThis.setTimeout = fn => { timers.set(++sequence, fn); return sequence; };
    globalThis.clearTimeout = id => timers.delete(id);
    for (const lang of (process.argv[3] === '--rust' ? ['rust'] : ['wast','xml'])) {
        const stock = (await load('@codemirror/lang-'+lang))[lang+'Language'];
        const strict = stock.configure({strict:true}, 'same name');
        const inherit = strict.configure({}, 'same name');
        const recover = inherit.configure({strict:false}, 'same name');
        assert.notEqual(strict.parser, inherit.parser);
        assert.notEqual(inherit.parser, recover.parser);
        assert.equal(stock.data, recover.data);
        const line = lang === 'wast' ? '(func "鳥😀") ;; tail' : lang === 'rust' ? 'fn f() { let s = "鳥😀"; }' : '<x word="鳥😀">text</x>';
        const raw = (line+'\r\n').repeat(310);
        const doc = raw.replaceAll('\r\n','\n');
        const invalid = lang === 'wast' ? ')' : lang === 'rust' ? 'fn (' : '<x a=>';
        const end = doc.length;
        const visible = doc.indexOf('鳥', 4100)+1;
        const results = {};
        const project = pos => Buffer.byteLength(doc.slice(0,pos).replaceAll('\n','\r\n'))+Math.max(0,pos-end);
        function summary(tree) {
            let depth=0, count=0, hash=2166136261, byteHash=hash;
            const errors=[];
            tree.iterate({enter(n) {
                for(const word of [depth,n.type.id,n.from,n.to,+!n.tree]) hash=Math.imul(hash^word,16777619);
                for(const word of [depth,n.type.id,project(n.from),project(n.to),+!n.tree]) byteHash=Math.imul(byteHash^word,16777619);
                depth++; count++;
                if(n.type.isError) errors.push([n.from,n.to]);
            }, leave(){depth--;}});
            return {count, hash:hash>>>0, byteHash:byteHash>>>0, errors};
        }
        // Observe both the stock state field and the language's installed worker.
        const slot = new Compartment();
        const view = {state:EditorState.create({doc: raw, extensions:slot.of(inherit)}), hasFocus:true,
            viewport:{from:0,to:80}, plugin(def){return this.worker ??= def.create(this);},
            dispatch(spec){const tr=this.state.update(spec); this.state=tr.state;
                this.worker.update({view:this, docChanged:tr.docChanged, selectionSet:!!tr.selection});}};
        let previous = [];
        function sample(key) {
            const tree = syntaxTree(view.state);
            const coverage = view.state.field(Language.state).context.treeLen;
            let layout = 2166136261;
            const objects = [], shared = [];
            function walk(t, at, depth) {
                const donor = previous.indexOf(t);
                if (donor >= 0) shared.push([objects.length, donor]);
                objects.push(t);
                const node = t instanceof Tree;
                for (const w of [depth,node ? t.type.id : 65535,at,at+t.length,
                    node ? t.prop(NodeProp.lookAhead) ?? 0 : 0, ...(node ? [] : t.buffer)])
                    layout = Math.imul(layout ^ w,16777619);
                if (node) t.children.forEach((c,i)=>walk(c,at+t.positions[i],depth+1));
            }
            walk(tree,0,0);
            results[key]={coverage, bytes:project(coverage), ...summary(tree), layout:layout>>>0, objects:objects.length, shared};
            previous = objects;
        }
        assert(syntaxParserRunning(view));
        function wake() {
            assert.equal(timers.size,1);
            const [[id,fn]] = timers; timers.delete(id); fn();
        }
        sample('initial');
        const old = syntaxTree(view.state);
        view.viewport = {from:visible-30,to:visible};
        view.worker.update({view, viewportChanged:true, docChanged:false, selectionSet:false});
        assert.equal(old, syntaxTree(view.state));
        view.dispatch({changes:{from:end,insert:invalid}});
        sample('scrolledEdit');
        assert.equal(results.scrolledEdit.coverage, visible);
        const saved = syntaxTree(view.state);
        let error;
        assert.throws(wake, e => {
            const m = /^No parse at (\d+)$/.exec(e.message);
            if (!(e instanceof SyntaxError) || !m) return false;
            error = Number(m[1]); return true;
        });
        assert.equal(syntaxTree(view.state), saved);
        view.dispatch({effects:slot.reconfigure(recover)});
        sample('recover');
        // The new state field starts with the initial viewport again.
        wake(); sample('recoverVisible');
        wake(); sample('recoveredEOF');
        assert(!syntaxParserRunning(view));
        assert(results.recoveredEOF.errors.length);
        view.dispatch({changes:{from:end,to:end+invalid.length},effects:slot.reconfigure(strict)});
        sample('restore');
        wake(); sample('restoreVisible');
        wake(); sample('restoredEOF');
        assert(!syntaxParserRunning(view));
        assert.deepEqual(results.restoredEOF.errors, []);
        assert.equal(results.restoredEOF.coverage,end);
        view.worker.destroy();
        for(const [key,parser] of [['bad',recover.parser],['good',strict.parser]]) {
            const input=key==='bad'?doc+invalid:doc;
            const parse=parser.startParse(input); parse.stopAt(visible);
            let stage; while(!(stage=parse.advance())) {}
            results[key+'Private']=summary(stage);
            results[key+'Cold']=summary(parser.parse(input));
        }
        console.log(JSON.stringify({lang,line,repeats:310,invalid,visible,byteViewportFrom:project(visible-30),error,byteError:project(error),results}));
    }
} finally {rmSync(dir,{recursive:true,force:true});}
