// node xml_package_worker.mjs <local archive root> > xml_package_worker.json
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'xml-package-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const m = await load('@codemirror/lang-xml');
    const {EditorState} = await load('@codemirror/state');
    const {Language, syntaxTree, ensureSyntaxTree, forceParsing} = await load('@codemirror/language');
    const part = '<!--' + 'X'.repeat(500) + '-->\n';
    const doc = '<root>\n' + part.repeat(18) + '<kid ro></kid>\n</root>';
    const pos = doc.indexOf(' ro>') + 3;
    function summary(tree) {
        let count = 0, hash = 2166136261, depth = 0;
        tree.iterate({enter(n) {
            for (const w of [depth++,n.type.id,n.from,n.to,Number(!n.tree)]) hash = Math.imul(hash ^ w,16777619);
            count++;
        }, leave(){depth--;}});
        return [count, hash >>> 0];
    }
    const cutoffs = [];
    for (let n = 1; ; n++) {
        let reads=0;
        Date.now=()=>reads++>=n?21:0;
        const state=EditorState.create({doc, extensions:m.xml()});
        const covered=state.field(Language.state).context.treeLen;
        const tree=syntaxTree(state);
        Date.now=()=>21;
        const resumed=ensureSyntaxTree(state,doc.length,Infinity);
        cutoffs.push([n,covered,...summary(tree),...summary(resumed)]);
        if (covered === 3000) break;
    }
    const elements=[{name:'root',top:true},{name:'kid',attributes:['role']}];
    Date.now = () => 1000;
    const view = {state:EditorState.create({doc, extensions:m.xml({elements})}), dispatch(spec){this.state=this.state.update(spec).state;}};
    function published() {
        const [source] = view.state.languageDataAt('autocomplete', pos);
        const result = source({state:view.state, pos, explicit:true});
        return {through:view.state.field(Language.state).context.treeLen, tree:summary(syntaxTree(view.state)), from:result?.from, labels:result?.options.map(o=>o.label)};
    }
    const partial = published();
    const saved = view.state;
    assert(ensureSyntaxTree(view.state,doc.length));
    const privateTree = summary(syntaxTree(saved));
    assert(forceParsing(view,doc.length));
    const cold=summary(m.xmlLanguage.parser.parse(doc));
    console.log(JSON.stringify({exports:Object.keys(m),cutoffs,cold,partial,privateTree,full:published()}));
} finally { rmSync(dir,{recursive:true,force:true}); }
