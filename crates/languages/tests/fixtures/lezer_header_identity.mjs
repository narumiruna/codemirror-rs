// node lezer_header_identity.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'lezer-header-'));
const saved = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {lezer} = await load('@codemirror/lang-lezer');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    Date.now = () => 0;
    const body = "@top Main { One }\nOne { " + "Item | ".repeat(680) + "Item }\nItem { 'i' }\n";
    const mount = state => {
        const cursor = syntaxTree(state).cursor(IterMode.IgnoreMounts);
        assert(cursor.firstChild());
        while (cursor.name !== 'Body') assert(cursor.nextSibling());
        return cursor.tree.prop(NodeProp.mounted).tree;
    };
    for (const pad of [0,12,24,26,80,140,1000]) {
        for (const multiline of [false,true]) {
            for (const insert of ['new','longer']) {
                const doc = '---\na: old' + (multiline ? '\nb: ' : ' ') + 'x'.repeat(pad) + '\n---\n' + body;
                const initial = EditorState.create({doc,extensions:yamlFrontmatter({content:lezer()})});
                assert(ensureSyntaxTree(initial,doc.length,Infinity));
                const full = initial.update({}).state, old = mount(full);
                const pos = doc.indexOf('old');
                const next = full.update({changes:{from:pos,to:pos+3,insert}}).state;
                const edited = mount(next);
                const large = tree => tree.topNode.getChildren('RuleDeclaration').find(n=>n.to-n.from>1024).getChild('Body').tree;
                console.log(JSON.stringify({pad,multiline,insert,same:old===edited,shared:large(old)===large(edited)}));
            }
        }
    }
} finally { Date.now = saved; rmSync(dir,{recursive:true,force:true}); }
