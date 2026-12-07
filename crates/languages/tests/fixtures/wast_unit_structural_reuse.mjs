// node crates/languages/tests/fixtures/wast_unit_structural_reuse.mjs <archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'wast-unit-structural-pins.'));
const realNow = Date.now;
try {
    const {pins, load} = pinnedModules(archives, scratch);
    assert.equal(pins.get('@codemirror/lang-wast').version, '6.0.2');
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    Date.now = () => 1;
    const depth = 2700, extra = 400;
    const prefix = ['(func)', ';; prefix 🦀'];
    const body = ['i32 "😀\\\ud800', '尾\\\udc00"'];
    const lines = [...prefix, '('.repeat(depth) + body[0], body[1] + ')'.repeat(depth)];
    const start = Text.of([...prefix, '']).length;
    const doc = Text.of(lines);
    const editor = (doc, language = wastLanguage) => EditorState.create({doc, extensions: language});
    const tree = state => ensureSyntaxTree(state, state.doc.length, Infinity);
    const edit = (state, from) => state.update({changes: [
        {from, insert: '('.repeat(extra)},
        {from: state.doc.length, insert: ')'.repeat(extra)},
    ]}).state;
    const undo = (state, from) => state.update({changes: [
        {from, to: from + extra},
        {from: state.doc.length - extra, to: state.doc.length},
    ]}).state;
    const before = editor(doc);
    const seed = tree(before);
    const wrapped = edit(before, start);
    const cold = editor(wrapped.doc);
    const hot = tree(wrapped);
    const app = tree => tree.topNode.lastChild;
    let retained = app(hot);
    for (let i = 0; i < extra; i++) retained = retained.getChild('App');
    const range = node => [node.from, node.to];
    assert.deepEqual(range(retained), range(app(seed)).map(at => at + extra));
    // Upstream leaves a margin at the edit seam before sharing a nested App.
    function firstShared(old, next, shift) {
        for (let i = 0; old && next; i++) {
            if (old.tree && old.tree === next.tree) {
                assert.deepEqual(range(next), range(old).map(at => at + shift));
                return i;
            }
            old = old.getChild('App');
            next = next.getChild('App');
        }
        return null;
    }
    const sharedDepth = firstShared(app(seed), retained, extra);
    const restoredDepth = firstShared(app(seed), app(tree(undo(wrapped, start))), 0);
    const later = edit(before, start + 32), laterTree = tree(later);
    let laterApp = app(laterTree);
    for (let i = 0; i < extra; i++) laterApp = laterApp.getChild('App');
    const splitDepth = firstShared(app(seed), laterApp, extra);
    assert.notEqual(sharedDepth, null);
    assert.notEqual(restoredDepth, null);
    assert.notEqual(splitDepth, null);
    // Move one opening wrapper inside the previously retained App. A
    // second edit must still find the deeper Trees in that retained object.
    const shiftInner = wrapped.update({changes:[
        {from:start, to:start + 1},
        {from:start + extra + 64, insert:'('}
    ]}).state;
    const secondTree = tree(shiftInner);
    const secondDepth = firstShared(app(hot), app(secondTree), 0);
    assert.notEqual(secondDepth, null);

    function rows(tree) {
        let depth = 0;
        const out = [];
        tree.iterate({
            enter: n => { out.push([depth++, n.name, n.from, n.to]); },
            leave: () => { depth--; },
        });
        return out;
    }
    function snapshot(rows) {
        let hash = 2166136261;
        for (const byte of Buffer.from(JSON.stringify(rows))) hash = Math.imul(hash ^ byte, 16777619);
        return {nodes: rows.length, errors: rows.filter(([, name]) => name === '⚠').length,
            hash: hash >>> 0, leaf: rows.find(([, name]) => name === 'String')};
    }
    function packing(tree) {
        let depth = 0, hash = 2166136261;
        tree.iterate({enter(n) {
            for (const word of [depth++, n.type.id, n.from, n.to, Number(!n.tree)])
                hash = Math.imul(hash ^ word, 16777619);
        }, leave() { depth--; }});
        return hash >>> 0;
    }
    const seedRows = rows(seed), hotRows = rows(hot), coldRows = rows(tree(cold));
    assert.equal(snapshot(seedRows).errors, 0);
    assert.equal(snapshot(hotRows).errors, 0);
    assert.ok(snapshot(coldRows).errors > 0);
    assert.deepEqual(rows(tree(undo(wrapped, start))), seedRows);
    assert.deepEqual(rows(tree(before)), seedRows);
    const strictLanguage = wastLanguage.configure({strict: true});
    const strictBefore = editor(doc, strictLanguage);
    const strictSeed = tree(strictBefore);
    assert.deepEqual(rows(strictSeed), seedRows);
    const strictWrapped = edit(strictBefore, start);
    const strictWarm = snapshot(rows(tree(strictWrapped)));
    assert.deepEqual(strictWarm, snapshot(hotRows));
    assert.deepEqual(rows(tree(undo(strictWrapped, start))), seedRows);
    assert.equal(tree(strictBefore), strictSeed);

    let strictOffset;
    assert.throws(() => strictLanguage.parser.parse(wrapped.doc.toString()), error => {
        strictOffset = Number(/^No parse at (\d+)$/.exec(error.message)?.[1]);
        return error instanceof SyntaxError && Number.isInteger(strictOffset);
    });
    // The byte attachment stores U+FFFD in place of isolated surrogates and
    // projects its raw CRLF to LF, as Text.of does for the pinned parser.
    const byteBefore = editor(Text.of(lines.map(line => line.toWellFormed())), strictLanguage);
    assert.deepEqual(rows(tree(byteBefore)), seedRows);
    const byteWarm = edit(byteBefore, start);
    assert.deepEqual(rows(tree(byteWarm)), hotRows);
    assert.deepEqual(rows(tree(undo(byteWarm, start))), seedRows);
    assert.throws(() => strictLanguage.parser.parse(byteWarm.doc.toString()),
        error => error instanceof SyntaxError && error.message === `No parse at ${strictOffset}`);

    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    console.log(JSON.stringify({prefix: prefix.map(units),
        body: body.map(units), depth, extra, start, strictOffset, sharedDepth, restoredDepth, splitDepth, splitWarm: snapshot(rows(laterTree)),
        seedApp: range(app(seed)), retainedApp: range(retained),
        packing: [seed, hot, tree(undo(wrapped, start)), laterTree, secondTree].map(packing),
        secondDepth, secondRows:snapshot(rows(secondTree)),
        before: snapshot(seedRows), wrapped: snapshot(hotRows), cold: snapshot(coldRows), strictWarm}));
} finally {
    Date.now = realNow;
    rmSync(scratch, {recursive: true, force: true});
}
