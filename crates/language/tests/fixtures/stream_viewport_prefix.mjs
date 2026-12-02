// node crates/language/tests/fixtures/stream_viewport_prefix.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-stream-viewport.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {ParseContext, StreamLanguage} = await load('@codemirror/language');
    const language = StreamLanguage.define({
        startState: () => ({lines: 0}),
        blankLine(state) { state.lines++; },
        token(stream, state) {
            stream.skipToEnd();
            return ++state.lines % 2 ? 'keyword' : 'string';
        },
    });
    const parts = [
        ['😀' + 'a'.repeat(508) + '\r\n', 1], // 511 units including the break
        ['b\r\r', 1], // cross the 512-unit bound, then parse one blank line
        ['本😀' + 'x'.repeat(101) + '\r\n', 40],
        ['tail', 1],
    ];
    const source = parts.map(([part, count]) => part.repeat(count)).join('');
    const state = EditorState.create({doc: source});
    const offsets = [0];
    let units = 0, bytes = 0;
    for (const scalar of source.match(/\r\n|[\s\S]/gu)) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        offsets[units] = bytes += Buffer.byteLength(scalar);
    }
    const byte = at => {
        assert.notEqual(offsets[at], undefined);
        return offsets[at];
    };
    assert.equal(units, state.doc.length);
    const summary = tree => {
        const tokens = [];
        tree.iterate({enter(node) {
            if (node.name === 'keyword' || node.name === 'string')
                tokens.push([byte(node.from), byte(node.to), node.name]);
        }});
        return {end: byte(tree.length), tokens};
    };
    const bootstrap = 3000, target = 3675;
    const context = ParseContext.create(language.parser, state, {from: 0, to: bootstrap});
    assert.equal(context.work(() => true, bootstrap), false);
    const firstRound = byte(context.parse.parsedPos);
    assert.equal(context.parse.parsedPos, 513);
    assert.equal(context.work(() => false, bootstrap), true);
    const initial = summary(context.tree);
    assert.ok(initial.end > byte(bootstrap) && initial.end < byte(units));
    assert.equal(context.updateViewport({from: 0, to: target}), false);
    assert.equal(context.work(() => false, target), true);
    const expanded = summary(context.tree);
    assert.ok(expanded.end > byte(target) && expanded.end < byte(units));
    assert.deepEqual(expanded.tokens.slice(0, initial.tokens.length), initial.tokens);
    context.updateViewport({from: 0, to: units});
    assert.equal(context.work(() => false), true);
    const complete = summary(context.tree);
    assert.equal(complete.end, byte(units));

    // Asking the same parser to work past the viewport registers a suffix skip.
    // The native prefix publication does not implement this ParseContext path.
    const narrow = ParseContext.create(language.parser, state, {from: 0, to: bootstrap});
    assert.equal(narrow.work(() => false), true);
    assert.deepEqual(summary(narrow.tree), initial);
    assert.equal(Boolean(narrow.isDone(units)), false);
    const skipped = narrow.skipped.map(({from, to}) => [byte(from), byte(to)]);
    assert.deepEqual(skipped, [[initial.end, complete.end]]);
    console.log(JSON.stringify({parts, firstRound, bootstrapAt: byte(bootstrap),
        expandAt: byte(target), initial, expanded, complete, skipped}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
