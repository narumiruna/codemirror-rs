// node parse_service_slice.mjs <local archive root> > parse_service_slice.json
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'parse-service-slice-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {ParseContext} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {Tree, NodeType} = await load('@lezer/common');
    const state = EditorState.create({doc: 'abcdefghijkl'});
    let trace = [], advances = 0;
    const parser = {startParse() { return {
        // Like a skipping parser, this job can publish past the viewport.
        stoppedAt: null, stopAt() {},
        advance() {
            trace.push('advance');
            if (++advances < 4) return null;
            ParseContext.get().skipUntilInView(5, 10);
            return new Tree(NodeType.none, [], [], state.doc.length);
        }
    }; }};
    const context = ParseContext.create(parser, state, {from:0, to:4});
    const work = budget => {
        let checks = 0;
        const ready = context.work(() => { trace.push('check'); return ++checks >= budget; }, 4);
        const result = {trace, ready};
        trace = [];
        return result;
    };
    const slices = [work(1), work(2), work(1), work(1)];
    const wakes = [5,10,8,8].map(at => context.updateViewport({from:at, to:at}));

    const {parser: json} = await load('@lezer/json');
    const {TreeFragment} = await load('@lezer/common');
    const strict = json.configure({strict: true});
    let input = '[' + '0,'.repeat(1200) + '0]';
    let fragments = [];
    function signature(tree) {
        let hash = 2166136261, depth = 0, count = 0;
        tree.iterate({enter(n) {
            for (const word of [depth++, n.type.id, n.from, n.to]) hash = Math.imul(hash ^ word, 16777619);
            count++;
        }, leave() { depth--; }});
        return {hash: hash >>> 0, count};
    }
    function publish() {
        try {
            const tree = strict.parse(input, fragments);
            fragments = TreeFragment.addTree(tree);
            return signature(tree);
        } catch (e) {
            const m = /^No parse at (\d+)$/.exec(e.message);
            if (!m) throw e;
            return {error: Number(m[1])};
        }
    }
    const trees = [publish()];
    function edit(from, to, insert) {
        input = input.slice(0, from) + insert + input.slice(to);
        fragments = TreeFragment.applyChanges(fragments, [{fromA:from, toA:to, fromB:from, toB:from+insert.length}]);
    }
    edit(1401, 1401, '10,');
    edit(1604, 1605, '2');
    trees.push(publish());
    edit(2004, 2005, '?');
    trees.push(publish());
    edit(2004, 2005, '3');
    trees.push(publish());
    let doc = EditorState.create({doc:'[0,1,2,3,4,5]'});
    let cx = ParseContext.create(json, doc, {from:0, to:3});
    const prefix = {firstDone: cx.work(() => true, 3)};
    function update(from, to, insert) {
        const tr = doc.update({changes: {from, to, insert}});
        doc = tr.state;
        cx = cx.changes(tr.changes, doc);
    }
    update(11, 12, '55');
    cx.work(() => false, 3);
    prefix.partial = signature(cx.tree);
    prefix.coverage = cx.treeLen;
    update(1, 2, '10');
    cx.work(() => false, doc.doc.length);
    prefix.full = signature(cx.tree);
    console.log(JSON.stringify({slices, skippedTreeEnd: context.treeLen, wakes, trees, prefix}));
} finally { rmSync(scratch, {recursive:true, force:true}); }
