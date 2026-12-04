// node crates/languages/tests/fixtures/json_unit_fragment_frontier.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'json-unit-fragment-frontier.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {Language, ParseContext, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');

    // The Object cannot fit in a 1024-unit TreeBuffer. The edited input is
    // one unit above the LR fragment cursor's 4 * 1024 activation threshold.
    const prefix = '[0,' + ' '.repeat(25) + '0,{"k":"' + 'a'.repeat(1017) + '"},0';
    const doc = prefix.padEnd(4093) + ',0]';
    const target = 31;
    const field = state => state.field(Language.state);
    const object = tree => tree.topNode.getChild('Array').getChild('Object');
    const rows = tree => {
        let depth = 0;
        const out = [];
        tree.iterate({enter: n => out.push([depth++, n.type.id, n.from, n.to]), leave: () => depth--});
        return out;
    };

    function capture(language, editUnreadTail = true) {
        const work = ParseContext.prototype.work;
        let slice = 8192;
        ParseContext.prototype.work = function (until, target) {
            assert.equal(typeof until, 'number');
            let steps = 0;
            return work.call(this, () => ++steps >= slice, target);
        };
        let seed, edited;
        try {
            seed = EditorState.create({doc, extensions: language});
            // Interrupt edit work after one advance, as in json_unit_schedule.
            slice = 1;
            const changes = [{from: 1, to: 2, insert: ' 1'}];
            if (editUnreadTail) changes.push({from: doc.length - 2, to: doc.length - 1, insert: '1'});
            edited = seed.update({changes}).state;
        } finally {
            ParseContext.prototype.work = work;
        }

        const cx = field(edited).context;
        const fragments = cx.fragments.map(f => [f.from, f.to, f.offset, f.openStart, f.openEnd]);
        assert.deepEqual(fragments, [[0, 2, 0, false, true], [3, 3002, -1, true, true]]);
        assert.equal(edited.doc.length, 4097);
        const seedTree = syntaxTree(seed), editTree = syntaxTree(edited);
        const oldObject = object(seedTree);
        assert.deepEqual([oldObject.from, oldObject.to], [30, 1055]);
        assert(oldObject.tree);
        const editCoverage = cx.treeLen;
        assert.equal(editCoverage, 1);
        assert.equal(editTree.length, 2);
        cx.updateViewport({from: 0, to: target});
        let steps = 0;
        assert(work.call(cx, () => ++steps >= 128, target));
        assert.equal(syntaxTree(edited), editTree); // Private until the worker effect.
        // Use the pinned idle worker's state effect, without running a DOM.
        const effect = Language.setState.of(new (field(edited).constructor)(cx));
        const hotState = edited.update({effects: effect}).state;
        const hot = syntaxTree(hotState);
        assert.equal(cx.treeLen, target);
        assert.equal(hot.length, 1056);
        assert.equal(object(hot).tree, oldObject.tree);
        assert.equal(syntaxTree(seed), seedTree);
        assert.equal(syntaxTree(edited), editTree);

        function coldAt(cutoff) {
            const parse = language.parser.startParse(edited.doc.toString());
            parse.stopAt(cutoff);
            let tree = null;
            for (let i = 0; tree == null && i < 128; i++) tree = parse.advance();
            assert(tree);
            assert.notEqual(object(tree).tree, oldObject.tree);
            return tree;
        }
        const cold = coldAt(target);
        assert.equal(cold.length, 32);
        const warm = {coverage: cx.treeLen, rows: rows(hot), sharedObject: true};

        // Shift the comma at the later cutoff. The forced repeat separates
        // two error records on the LR tape, even though it is not a named node.
        const nextTarget = object(hot).to;
        cx.updateViewport({from: 0, to: nextTarget});
        steps = 0;
        assert(work.call(cx, () => ++steps >= 128, nextTarget));
        const nextEffect = Language.setState.of(new (field(hotState).constructor)(cx));
        const next = syntaxTree(hotState.update({effects: nextEffect}).state);
        assert.equal(syntaxTree(hotState), hot);
        assert.equal(cx.treeLen, nextTarget);
        assert.notEqual(object(next).tree, oldObject.tree);
        const nextRows = rows(next);
        assert.deepEqual(nextRows.slice(-2), [[2, 0, 1057, 1057], [2, 0, 1057, 1057]]);
        assert.deepEqual(rows(coldAt(nextTarget)), nextRows);
        return {target, fragments,
            seed: {coverage: field(seed).context.treeLen, rows: rows(seedTree)},
            edit: {coverage: editCoverage, rows: rows(editTree)},
            warm, cold: {coverage: target, rows: rows(cold), sharedObject: false},
            followUp: {coverage: nextTarget, rows: nextRows, sharedObject: false}};
    }

    const expected = capture(jsonLanguage);
    for (const strict of [false, true]) {
        const language = jsonLanguage.configure({strict});
        for (const editUnreadTail of [false, true]) {
            assert.deepEqual(capture(language, editUnreadTail), expected);
        }
    }
    console.log(JSON.stringify(expected));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
