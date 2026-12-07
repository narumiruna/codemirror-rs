// node crates/state/tests/fixtures/numeric_text.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'numeric-text-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const name = '@codemirror/state', {Text, ChangeSet, EditorState} = await load(name);
    assert.equal(pins.get(name).version, '6.7.6');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const label = n => Object.is(n, -0) ? '-0' : String(n);
    const attempt = f => { try { return f(); } catch (e) { return e.name; } };
    for (const lines of [[''], ['😀', '', 'a\nb', '\ud800'], Array.from({length: 70}, (_, i) => ['😀', '', '\udc00'][i % 3])]) {
        const doc = Text.of(lines), mid = doc.line(Math.ceil(doc.lines / 2)).from;
        const positions = [-Infinity, -.5, -0, 0, .5, 1, 1.5, mid - .5, mid, mid + .5, doc.lines, doc.length, doc.length + .25, Infinity, NaN];
        const describe = l => [l.number, l.from, l.to, units(l.text)];
        const sep = '\ud800|';
        const queries = positions.map(p => ({p: label(p), at: attempt(() => describe(doc.lineAt(p))), line: attempt(() => describe(doc.line(p))),
            slices: [p - 1, p, p + .5, p + 2.25, NaN].map(q => [label(q), units(doc.sliceString(p, q, sep))]), tail: units(doc.sliceString(p, undefined, sep))}));
        console.log(JSON.stringify({lines: lines.map(units), sep: units(sep), queries}));
    }
    // An upstream Text may have a length that is not its code-unit count.
    const part = Text.of(['ab']).slice(.5, 1);
    console.log(JSON.stringify({slice: [part.length, part.toJSON(), units(part.toString())],
        wire: [-1, .5, 2, 3].map(n => [n, attempt(() => EditorState.fromJSON({doc: 'ab',selection:{main:0,ranges:[{anchor:n,head:n}]}}).selection.main.head),
            attempt(() => ChangeSet.fromJSON([n]).toJSON())])}));
} finally { rmSync(root, {recursive: true, force: true}); }
