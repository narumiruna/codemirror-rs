// node crates/languages/tests/fixtures/json_unit_buffer_boundary.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'json-unit-buffer-boundary.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {Language, ParseContext, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const field = state => state.field(Language.state);
    const object = (tree, start) => tree.topNode.getChild('Array').getChildren('Object').find(n => n.from === start);
    const sample = (coverage, tree, old) => {
        let depth = 0;
        const rows = [];
        tree.iterate({enter: n => rows.push([depth++, n.type.id, n.from, n.to]), leave: () => depth--});
        return old ? {coverage, rows, sharedObject: !!old.tree && object(tree, old.from + 1)?.tree === old.tree} : {coverage, rows};
    };

    function capture(strict, kind) {
        // At the same width and position, a first array value packs into a
        // TreeBuffer; the repeated value here needs a Tree of its own.
        const repeated = kind === 'standalone';
        const later = kind === 'after-buffer';
        const prefix = repeated ? '[0,' + ' '.repeat(25) + '0,' : '[' + ' '.repeat(29);
        const makeObject = n => '{"k":"' + 'a'.repeat(n) + '"}';
        const first = prefix + makeObject(1016) + ',0';
        const doc = (later ? first + ',' + makeObject(1017) + ',0' : first).padEnd(4093) + ',0]';
        const language = jsonLanguage.configure({strict});
        const work = ParseContext.prototype.work;
        let slice = 8192;
        ParseContext.prototype.work = function (_, target) {
            let steps = 0;
            return work.call(this, () => ++steps >= slice, target);
        };
        let seed, edited;
        try {
            seed = EditorState.create({doc, extensions: language.extension});
            slice = 1;
            edited = seed.update({changes: [
                {from: 1, to: 2, insert: repeated ? ' 1' : '  '},
                {from: 4094, to: 4095, insert: '1'},
            ]}).state;
        } finally {
            ParseContext.prototype.work = work;
        }
        const cx = field(edited).context;
        const seedTree = syntaxTree(seed), editTree = syntaxTree(edited);
        const firstObject = object(seedTree, 30);
        assert.equal(firstObject.to, 1054);
        assert.equal(!!firstObject.tree, repeated); // A buffer entry has no Tree identity.
        // A buffered 1024-unit Object must not hide a later standalone Object.
        const old = later ? object(seedTree, 1057) : firstObject;
        assert.equal(old.to, later ? 2082 : 1054);
        assert.equal(!!old.tree, repeated || later);
        const fragments = cx.fragments.map(f => [f.from, f.to, f.offset, f.openStart, f.openEnd]);
        assert.deepEqual(fragments, [[0, 2, 0, false, true], [3, 3002, -1, true, true]]);
        const target = old.from + 1;
        const expected = {kind, fragments, target,
            seed: sample(field(seed).context.treeLen, seedTree),
            edit: sample(cx.treeLen, editTree, old)};
        const publishAt = (state, target) => {
            cx.updateViewport({from: 0, to: target});
            let steps = 0;
            assert(work.call(cx, () => ++steps >= 128, target));
            const effect = Language.setState.of(new (field(state).constructor)(cx));
            return state.update({effects: effect}).state;
        };
        const warm = publishAt(edited, target);
        expected.warm = sample(cx.treeLen, syntaxTree(warm), old);
        assert.equal(expected.warm.coverage, target);
        assert.equal(expected.warm.sharedObject, repeated || later);
        assert.equal(syntaxTree(warm).length, old.tree ? old.to + 1 : target + 1);
        assert.equal(syntaxTree(edited), editTree);
        assert.equal(syntaxTree(seed), seedTree);

        const coldAt = cutoff => {
            const parse = language.parser.startParse(edited.doc.toString());
            parse.stopAt(cutoff);
            let tree = null;
            for (let i = 0; tree == null && i < 128; i++) tree = parse.advance();
            assert(tree);
            return sample(cutoff, tree, old);
        };
        expected.cold = coldAt(target);
        assert.equal(expected.cold.sharedObject, false);
        assert.equal(expected.cold.rows[0][3], target + 1);
        if (repeated) {
            const cutoff = 1055;
            const published = syntaxTree(warm);
            const next = publishAt(warm, cutoff);
            expected.followUp = sample(cx.treeLen, syntaxTree(next), old);
            assert.equal(syntaxTree(warm), published);
            assert.deepEqual(expected.followUp, coldAt(cutoff));
            assert.deepEqual(expected.followUp.rows.slice(-2), [[2, 0, 1056, 1056], [2, 0, 1056, 1056]]);
        } else if (!later) {
            assert.deepEqual(expected.warm, expected.cold);
        }
        return expected;
    }

    for (const kind of ['standalone', 'buffered', 'after-buffer']) {
        const permissive = capture(false, kind);
        assert.deepEqual(capture(true, kind), permissive);
        console.log(JSON.stringify(permissive));
    }
    for (const [name] of installed) {
        const pin = pins.get(name);
        console.error(`${name}@${pin.version} ${pin.integrity}`);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
