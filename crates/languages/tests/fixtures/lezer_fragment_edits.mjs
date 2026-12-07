// node lezer_fragment_edits.mjs <offline archive root> > lezer_fragment_edits.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {resolve, join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'lezer-fragments-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {TreeFragment} = await load('@lezer/common');
    const {EditorState} = await load('@codemirror/state');
    const {DocInput} = await load('@codemirror/language');
    const template = "@top Main { 'head' }\r\n// 🦀\rSpare { x }\nGuard1 { y }\r\nOne { '🦀' PAYLOAD x }\nGuard2 { z }\rMiddle { 'mid' }\nGuard3 { x }\nTwo { 'inner' GuardAtom | ( PAYLOAD y ) }\r\nGuard4 { z }\r\nEnd { 'tail' }\n";
    const part = '@digit | ', repeat = 490;
    const source = template.replaceAll('PAYLOAD', part.repeat(repeat)).replaceAll('Guard', ' '.repeat(1100) + 'Guard');
    function snapshot(tree, map) {
        let hash = 2166136261, count = 0, errors = 0, level = 0;
        tree.iterate({enter(n) {
            for (const word of [level++, n.type.id, map[n.from], map[n.to]])
                hash = Math.imul(hash ^ word, 16777619) >>> 0;
            count++;
            if (n.type.isError) errors++;
        }, leave() { level--; }});
        return [count, errors, hash];
    }
    function bufferHash(tree) {
        let hash = 2166136261;
        tree.iterate({enter(n) { hash = Math.imul(hash ^ Number(n.tree == null), 16777619) >>> 0; }});
        return hash;
    }
    function objects(tree) {
        const found = [];
        const add = t => { found.push(t); t.children?.forEach(add); };
        add(tree);
        return found;
    }
    function byteMap(source, lf) {
        const map = [0];
        let byte = 0;
        for (const match of source.matchAll(lf ? /./gsu : /\r\n|./gsu)) {
            const ch = match[0];
            if (ch.codePointAt(0) > 0xffff) map.push(byte);
            byte += Buffer.byteLength(ch);
            map.push(byte);
        }
        return map;
    }
    for (const lf of [false, true]) for (const strict of [false, true]) {
        const language = strict ? lezerLanguage.configure({strict}, 'strict grammar') : lezerLanguage;
        const state = EditorState.create({doc: source, extensions: [language, lf ? EditorState.lineSeparator.of('\n') : []]});
        const before = language.parser.parse(new DocInput(state.doc));
        function bodies(tree, doc) {
            return ['One', 'Two'].map(label => tree.resolve(doc.indexOf('{', doc.indexOf(label)) + 1, -1).parent);
        }
        function parens(tree, doc) {
            const p = tree.resolve(doc.indexOf('(') + 1, -1).parent;
            assert.equal(p.name, 'ParenExpression');
            return p.tree;
        }
        const input = state.doc.toString();
        const prior = bodies(before, input);
        // Keep the same two literal units but use an escaped lone surrogate
        // in the unit editor. This source cannot pass through UTF-8.
        const lossless = s => s.replace("'🦀'", "'\\\ud800'");
        const unitState = EditorState.create({doc: lossless(source), extensions: [language, lf ? EditorState.lineSeparator.of('\n') : []]});
        const unitBefore = language.parser.parse(new DocInput(unitState.doc));
        const identity = doc => Array.from({length:doc.length+1}, (_,i)=>i);
        assert.deepEqual(snapshot(unitBefore,identity(unitState.doc)),snapshot(before,identity(state.doc)));
        for (const [id, replacements] of [
            ['shifted', [['head','initial'], ['mid','middle'], ['tail','end']]],
            ['unshifted', [['head','HEAD'], ['mid','MID'], ['tail','TAIL']]],
            ['open-edge', [['One ', 'One   '], ['mid', 'middle'], ['tail', 'end']]],
            ['nested', [['head','initial'], ['inner', 'edited'], ['tail','end']]],
            ['inside', [['head','initial'], ['|  x }','|  z }'], ['tail','end']]],
            ['repair', [['head','initial'], ['tail',"' @unknown '"]]],
        ]) {
            const specs = replacements.map(([a,b]) => {
                const at = input.indexOf(a); assert(at >= 0); return {from:at, to:at+a.length, insert:b};
            });
            const changes = state.changes(specs), next = changes.apply(state.doc), ranges = [];
            changes.iterChangedRanges((fromA,toA,fromB,toB) => ranges.push({fromA,toA,fromB,toB}));
            const fragments = TreeFragment.applyChanges(TreeFragment.addTree(before), ranges);
            const bytes = byteMap(source, lf), edits = specs.map(({from,to,insert}) => [bytes[from], bytes[to], from, to, insert]);
            let raw = Buffer.from(source);
            for (const [from,to,,,insert] of edits.slice().reverse()) raw = Buffer.concat([raw.subarray(0,from),Buffer.from(insert),raw.subarray(to)]);
            const newBytes = byteMap(raw.toString(), lf);
            assert.equal(newBytes.length, next.length + 1);
            const unitDoc = changes.apply(unitState.doc);
            const unitFragments = TreeFragment.applyChanges(TreeFragment.addTree(unitBefore), ranges);
            assert.equal(unitDoc.toString(), lossless(next.toString()));
            let result;
            try {
                const tree = language.parser.parse(new DocInput(next), fragments);
                const cold = language.parser.parse(new DocInput(next));
                const shared = bodies(tree,next.toString()).map((n,i) => !!n.tree && n.tree === prior[i].tree);
                const unitTree = language.parser.parse(new DocInput(unitDoc), unitFragments);
                const units = snapshot(unitTree,identity(unitDoc));
                assert.deepEqual(units,snapshot(cold,identity(next)));
                assert.deepEqual(units,snapshot(tree,identity(next)));
                assert(parens(before,input));
                const parenShared = parens(tree,next.toString()) === parens(before,input);
                const oldObjects = objects(unitBefore), newObjects = objects(unitTree);
                const sharedObjects = newObjects.flatMap((o,i) => {
                    const j = oldObjects.indexOf(o);
                    return j < 0 ? [] : [[i,j]];
                });
                result = {units, bytes:snapshot(tree,newBytes), buffers:bufferHash(unitTree), shared, parenShared,
                    objects:[oldObjects.length,newObjects.length], identity:sharedObjects};
                const coldBuffers = bufferHash(cold);
                if (result.buffers !== coldBuffers) {
                    const coldRows = [], changed = [];
                    cold.iterate({enter(n) { coldRows.push(n.tree == null); }});
                    let i = 0;
                    unitTree.iterate({enter(n) {
                        const was = coldRows[i++], now = n.tree == null;
                        if (was !== now) changed.push([n.type.id,n.from,n.to,was,now]);
                    }});
                    result.coldBuffers = coldBuffers;
                    result.changedBuffers = changed;
                }
            } catch (e) {
                const match = /^No parse at (\d+)$/.exec(e.message);
                if (!strict || !match) throw e;
                assert.throws(() => language.parser.parse(new DocInput(unitDoc), unitFragments), {message:e.message});
                result = {error:[+match[1],newBytes[+match[1]]]};
            }
            console.log(JSON.stringify({id,lf,strict,template,part,repeat,edits,
                beforeUnits:snapshot(before,identity(state.doc)),beforeBytes:snapshot(before,bytes),beforeBuffers:bufferHash(unitBefore),...result}));
        }
    }
} finally { rmSync(scratch,{recursive:true,force:true}); }
