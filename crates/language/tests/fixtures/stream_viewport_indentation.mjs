// node crates/language/tests/fixtures/stream_viewport_indentation.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-stream-viewport-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {IndentContext, Language, ParseContext, StreamLanguage, getIndentation, syntaxTree} =
        await load('@codemirror/language');
    const calls = [];
    const language = StreamLanguage.define({
        startState(unit) {
            calls.push(['start', unit]);
            return {n: 0};
        },
        copyState(state) {
            calls.push(['copy', state.n]);
            return {...state};
        },
        blankLine(state) {
            calls.push(['blank', state.n]);
            state.n += 10;
        },
        token(stream, state) {
            const indent = stream.indentation();
            calls.push(['token', state.n, stream.string.codePointAt(0), indent]);
            state.n += indent + 1;
            stream.skipToEnd();
            return 'keyword';
        },
        indent(state, after, cx) {
            const lineIndent = cx.lineIndent(cx.pos);
            calls.push(['indent', state.n, after.codePointAt(0) ?? null, lineIndent,
                cx.column(cx.pos), cx.textAfterPos(cx.pos).length]);
            return state.n + lineIndent;
        },
    });

    for (const [name, separator, parts] of [
        ['raw mixed endings', null, [
            ['😀' + 'a'.repeat(509) + '\r\n', 1], ['\r', 1],
            ['\t本😀' + 'x'.repeat(123) + '\r', 27], ['    tail😀', 1],
        ]],
        ['stored boundaries and literal line endings', '::', [
            ['#' + '😀'.repeat(255) + '::', 1], ['\n::', 1], ['\t本\r\n😀::', 1],
            ['\t本😀' + 'x'.repeat(123) + '\r::', 27], ['    tail😀', 1],
        ]],
    ]) {
        const input = parts.map(([part, count]) => part.repeat(count)).join('');
        const extensions = [language.extension];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        const state = EditorState.create({doc: input, extensions});
        const source = separator ? input.split(separator).join('\n') : input;
        function byteOffsets(state, source) {
            const offsets = new Map([[0, 0]]);
            let pos = 0, byte = 0;
            for (const part of separator ? source : source.match(/\r\n|[\s\S]/gu)) {
                pos += part === '\r\n' ? 1 : part.length;
                offsets.set(pos, byte += Buffer.byteLength(part));
            }
            assert.equal(pos, state.doc.length);
            return pos => {
                assert.ok(offsets.has(pos), `unrepresentable position ${pos}`);
                return offsets.get(pos);
            };
        }
        const byteAt = byteOffsets(state, source);
        const context = ParseContext.create(language.parser, state, {from: 0, to: 3000});
        assert.equal(context.work(() => false, 3000), true);
        const initialEnd = context.tree.length;
        assert.ok(initialEnd >= 3000 && initialEnd < state.doc.length);
        function publication(state, context, byteAt) {
            // Publish only the current ParseContext tree, without scheduling browser work.
            const published = state.update({effects: Language.setState.of({context, tree: context.tree})}).state;
            const end = syntaxTree(published).length;
            const probes = [];
            function probe(label, at, simulateBreak, double = false, override = null) {
                const cx = new IndentContext(published, {
                    simulateBreak,
                    simulateDoubleBreak: double,
                    overrideIndentation: override && (from => from === override[0] ? override[1] : -1),
                });
                calls.length = 0;
                const column = getIndentation(cx, at);
                probes.push({label, at: byteAt(at), breakAt: simulateBreak == null ? null : byteAt(simulateBreak),
                    double, override: override && [byteAt(override[0]), override[1]], column, calls: calls.splice(0)});
            }
            probe('start', 0);
            probe('origin double break', 0, 0, true);
            probe('before first chunk end', 511);
            probe('first chunk end', 512);
            probe('next stored position', 513);
            probe('after the stored boundary', 514);
            probe('simulated split', 514, 514);
            if (separator) probe('inside a content CRLF', 517);
            probe('initial coverage end', initialEnd);
            probe('just beyond initial coverage', initialEnd + 1);
            probe('EOF', state.doc.length);
            probe('override on the first line', 3, undefined, false, [0, 3]);
            probe('replay with an override', 514, undefined, false, [0, 3]);
            return {end: byteAt(end), probes};
        }
        const initial = publication(state, context, byteAt);
        const from = state.doc.lineAt(state.doc.length).from;
        assert.ok(from > initialEnd);
        const insert = '\tnew本';
        const edit = [byteAt(from), byteAt(state.doc.length), insert];
        const tr = state.update({changes: {from, to: state.doc.length, insert}});
        const editedSource = source.slice(0, -'    tail😀'.length) + insert;
        const editedByteAt = byteOffsets(tr.state, editedSource);
        context.updateViewport({from: 0, to: initialEnd});
        const next = context.changes(tr.changes, tr.state);
        assert.equal(next.work(() => false, initialEnd), true);
        const edited = publication(tr.state, next, editedByteAt);
        assert.equal(edited.end, initial.end);
        next.updateViewport({from: 0, to: tr.state.doc.length});
        assert.equal(next.work(() => false), true);
        const complete = publication(tr.state, next, editedByteAt);
        assert.equal(complete.end, Buffer.byteLength(editedSource));
        console.log(JSON.stringify({name, separator, parts, edit, initial, edited, complete}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
