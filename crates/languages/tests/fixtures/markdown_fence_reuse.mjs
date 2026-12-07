// node markdown_fence_reuse.mjs <local npm archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'markdown-fence-reuse-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {EditorState} = await load('@codemirror/state');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {NodeProp, IterMode} = await load('@lezer/common');
    Date.now = () => 1000;
    for (const [id, first, second] of [
        ['cpp', 'void f() {', '}'], ['css', 'p {', 'color: red }'],
        ['go', 'package main', 'func f() {}'], ['java', 'class X {', '}'],
        ['javascript', 'function f() {', '}'], ['tsx', 'const f =', '<p/>;'],
        ['json', '{"x":', '42}'], ['lezer', '@top Main {', '"word" }'],
        ['less', 'p {', 'color: red }'], ['python', 'def f():', '  pass'],
        ['rust', 'pub struct X<T> {', 'field: T }'], ['sass', 'p', '  color: red'],
        ['scss', 'p {', 'color: red }'], ['wast', '(module', '(func))'],
        ['xml', '<root>', '</root>'], ['yaml', 'key:', '  field: 42'],
    ]) {
        const module = await load('@codemirror/lang-' + ({scss:'sass',tsx:'javascript'}[id] ?? id));
        const language = id === 'sass' ? module.sass({indented:true}).language
            : id === 'scss' ? module.sassLanguage : module[id + 'Language'];
        assert(language);
        const calls = [];
        const codeLanguages = word => { calls.push(word); return word === id ? language : null; };
        const doc = ['head🦀', '', '> ```'+id, '> '+first, '> '+second, '> ```', '', 'q'.repeat(180), '',
            '```'+id, first, second, '```', '', 's'.repeat(180), '', 'tail'].join('\n');
        const view = {state:EditorState.create({doc, extensions:markdown({codeLanguages})}),
            dispatch(spec) { this.state = this.state.update(spec).state; }};
        let previous = [];
        function snapshot() {
            assert(forceParsing(view, view.state.doc.length));
            const current = [], mounts = [];
            syntaxTree(view.state).iterate({mode:IterMode.IgnoreMounts, enter(n) {
                const m = n.tree?.prop(NodeProp.mounted);
                if (n.name !== 'FencedCode' || !m) return;
                const ranges = m.overlay.map(r => [r.from+n.from,r.to+n.from]);
                const base = ranges[0][0];
                let count = 0, hash = 2166136261, depth = 0;
                m.tree.iterate({enter(c) {
                    for (const w of [depth++,c.type.id,c.from+base,c.to+base]) hash = Math.imul(hash ^ w, 16777619);
                    count++;
                },leave() {depth--;}});
                mounts.push({host:[n.from,n.to], ranges, count, hash:hash>>>0, shared:previous.indexOf(m.tree)});
                current.push(m.tree);
            }});
            previous = current;
            return {mounts, calls:calls.splice(0)};
        }
        const steps = [snapshot()], edits = [];
        function edit(from,to,insert) {
            view.dispatch({changes:{from,to,insert}});
            edits.push([from,to,insert]); steps.push(snapshot());
        }
        edit(1,1,'!');
        let pos = view.state.doc.toString().indexOf('> '+second) + 2;
        edit(pos,pos,' ');
        pos = view.state.doc.length;
        edit(pos,pos,'?');
        pos = view.state.doc.toString().indexOf('```'+id) + 3;
        edit(pos,pos+id.length,'unknown');
        pos = view.state.doc.length;
        edit(pos,pos,'!');
        assert.equal(steps[0].mounts[0].ranges.length,2);
        assert.deepEqual(steps[1].mounts.map(m=>m.shared),[0,1]);
        assert.deepEqual(steps[2].mounts.map(m=>m.shared),[-1,1]);
        assert.deepEqual(steps[3].mounts.map(m=>m.shared),[0,1]);
        assert.deepEqual(steps[4].mounts.map(m=>m.shared),[1]);
        console.log(JSON.stringify({id,doc,edits,steps}));
    }
} finally { rmSync(dir,{recursive:true,force:true}); }
