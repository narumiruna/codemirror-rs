// node lr_factory_switch.mjs <offline archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'lr-factory-switch-'));
const now = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const {rust} = await load('@codemirror/lang-rust');
    const {json} = await load('@codemirror/lang-json');
    Date.now = () => 0;
    const slot = new Compartment(), first = 'fn f() {} // \ud800😀\n'.repeat(360);
    const second = '[\n' + '{"k":"\ud800😀"},\n'.repeat(370) + 'null]';
    const a = EditorState.create({doc:first,extensions:slot.of(rust())});
    function snapshot(tree) {
        let count=0, named=2166136261, hash=2166136261;
        tree.iterate({enter(n) {
            for (const x of [n.type.id,n.from,n.to]) named=Math.imul(named^x,16777619);
            for (const x of [n.type.id,n.from,n.to,+!n.tree]) hash=Math.imul(hash^x,16777619);
            count++;
        }});
        return [tree.type.name,tree.length,count,named>>>0,hash>>>0];
    }
    // The package factories share no tree. Replacing a parser and a document
    // in one transaction must not attach the old parser's private result.
    const r = ensureSyntaxTree(a, a.doc.length, Infinity);
    const retained = a.update({}).state;
    assert.equal(syntaxTree(retained), r);
    const b = retained.update({changes:{from:0,to:first.length,insert:second}, effects:slot.reconfigure(json())}).state;
    const j = ensureSyntaxTree(b,b.doc.length,Infinity);
    const published = b.update({}).state;
    assert.equal(syntaxTree(published),j);
    assert.equal(syntaxTree(retained),r);
    for (const tree of [r,j]) console.log(snapshot(tree).join('\t'));
} finally { Date.now=now; rmSync(scratch,{recursive:true,force:true}); }
