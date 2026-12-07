// node crates/languages/tests/fixtures/lezer_unit_declaration_identity.mjs <offline archive root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-lezer-declaration-identity.'));
const now = Date.now;
const rows = tree => {
    const out = [];
    let depth = 0;
    tree.iterate({
        enter(n) { out.push([depth++, n.type.id, n.name, n.from, n.to]); },
        leave() { depth--; },
    });
    return out;
};

try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Preflight all archives, so the verifier cannot take its download branch.
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {parser} = await load('@lezer/lezer');
    const {Tree, TreeBuffer, TreeFragment} = await load('@lezer/common');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');

    const lines = ["@top Main { 'old' }", '', "Left { 'a' }", '',
        "Keep { '😀\\\ud800z" + 'x'.repeat(1300) + "' }", '', "Right { 'b' }", '',
        "Tail { 'end' }", '', ''];
    for (const i of [1, 3, 5, 7, 9]) lines[i] = ' '.repeat(800);
    const doc = Text.of(lines), source = doc.toString();
    const start = doc.line(5).from;
    function standalone(tree, at) {
        const node = tree.topNode.getChildren('RuleDeclaration').find(n => n.from === at);
        assert(node);
        assert.equal(node.from, at);
        assert(node.tree instanceof Tree && !(node.tree instanceof TreeBuffer));
        assert(node.tree.length > 1024);
        return node.tree;
    }
    function standaloneTrees(tree) {
        const found = new Set(), todo = [tree];
        while (todo.length) {
            const current = todo.pop();
            if (!(current instanceof Tree)) continue;
            found.add(current);
            todo.push(...current.children);
        }
        return found;
    }
    const packedLines = lines.map(line => {
        const runs = [];
        for (let at = 0; at < line.length;) {
            const from = at, unit = line.charCodeAt(at++);
            while (line.charCodeAt(at) === unit) at++;
            runs.push([unit, at - from]);
        }
        return runs;
    });
    const rawBefore = parser.parse(source);
    const rawTarget = standalone(rawBefore, start);
    const head = source.indexOf('old'), tail = source.indexOf('end');
    const inside = source.indexOf('z', start);
    const cases = [
        ['unshifted', [[head, head + 3, 'new'], [tail, tail + 3, 'fin']], true],
        ['shifted', [[head, head + 3, 'longer'], [tail, tail + 3, 'new']], true],
        ['changed', [[head, head + 3, 'longer'], [inside, inside + 1, 'q'], [tail, tail + 3, 'new']], false],
    ];
    for (const [id, edits] of [
        ['no left guard', [[doc.line(3).from+8,doc.line(3).from+9,'abcd'],[tail,tail+3,'fin']]],
        ['recovered tail', [[head,head+3,'longer'],[doc.line(9).from+12,doc.line(9).from+12,' =']]],
    ]) {
        const changes = EditorState.create({doc}).changes(edits.map(([from,to,insert]) => ({from,to,insert})));
        const ranges = [];
        changes.iterChangedRanges((fromA,toA,fromB,toB) => ranges.push({fromA,toA,fromB,toB}));
        const current = changes.apply(doc);
        const after = parser.parse(current.toString(), TreeFragment.applyChanges(TreeFragment.addTree(rawBefore),ranges));
        console.log(JSON.stringify({control:id, shared:standalone(after,current.line(5).from) === rawTarget}));
    }
    Date.now = () => 0;
    for (const strict of [false, true]) {
        const language = lezerLanguage.configure({strict});
        const old = EditorState.create({doc, extensions: [language]});
        const view = {state: old, viewport: {from: 0, to: doc.length}, dispatch(spec) {
            this.state = this.state.update(spec).state;
        }};
        assert(forceParsing(view, doc.length, 100));
        const retained = view.state, before = syntaxTree(retained), target = standalone(before, start);
        assert(syntaxTreeAvailable(retained, doc.length));
        assert.deepEqual(rows(before), rows(rawBefore));
        let unchangedShape;
        for (const [id, edits, shared] of cases) {
            view.state = retained;
            const changes = retained.changes(edits.map(([from, to, insert]) => ({from, to, insert})));
            const ranges = [];
            changes.iterChangedRanges((fromA, toA, fromB, toB) => ranges.push({fromA, toA, fromB, toB}));
            view.dispatch({changes});
            const current = view.state.doc;
            view.viewport.to = current.length;
            assert(forceParsing(view, current.length, 100));
            const tree = syntaxTree(view.state), at = current.line(5).from;
            assert(syntaxTreeAvailable(view.state, current.length));
            const cold = parser.parse(current.toString());
            assert(!standaloneTrees(cold).has(rawTarget));
            const fragments = TreeFragment.applyChanges(TreeFragment.addTree(rawBefore), ranges);
            const rawEdited = parser.parse(current.toString(), fragments);
            assert.equal(standalone(rawEdited, at) === rawTarget, shared, id);
            assert.deepEqual(rows(rawEdited), rows(cold));
            const after = rows(tree);
            assert.deepEqual(after, rows(cold));
            if (shared) unchangedShape = after;
            else assert.deepEqual(after, unchangedShape, 'literal edit keeps the same rows');
            assert.equal(standalone(tree, at) === target, shared, id);
            assert.equal(standaloneTrees(tree).has(target), shared, id);
            assert.equal(syntaxTree(retained), before);
            console.log(JSON.stringify({id, strict, lines: packedLines,
                edits, at, start, shared, before: rows(before), after}));
        }
    }
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
