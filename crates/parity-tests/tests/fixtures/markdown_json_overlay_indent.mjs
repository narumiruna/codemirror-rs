// Replay JSON indentation and the Enter fallback in real Markdown overlays.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-markdown-json-overlay-indent.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {getIndentation, IndentContext, indentNodeProp, syntaxTree} = await load('@codemirror/language');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const {markdown, insertNewlineContinueMarkup} = await load('@codemirror/lang-markdown');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    // Coordinates are relative to the lines of the fence, not the lead-in.
    const array = ['> ```json', '> [', '>  1,', '>  2', '> ]', '> ```'];
    const arrayProbes = [
        ['opening prefix', 1, 1], ['previous segment end', 2, 0],
        ['inside quote gap', 2, 1], ['next segment start', 2, 2], ['inside JSON', 2, 3],
        ['later segment end', 3, 0], ['later quote gap', 3, 1], ['closing delimiter lookahead', 4, 1],
        ['last segment start past fallback bound', 4, 2], ['complete last segment end', 4, 3],
        ['closing fence prefix', 5, 1],
    ];
    for (const [name, lines, lead, lineBreak, probes, rootIndent, stored = false] of [
        ['quoted array', array, [], '\n', arrayProbes],
        ['shifted quoted array', array, ['hello 💡', ''], '\n', arrayProbes],
        ['quoted nested object with CRLF',
            ['  > ```json', '  > {', '  >   "💡": [', '  >    0,', '  >    9', '  >    ]', '  > }', '  > ```'],
            [], '\r\n', [
                ['indented quote gap', 3, 3], ['later segment end', 5, 0],
                ['inside JSON closer', 5, 7], ['outside the fallback bound', 6, 3],
            ]],
        ['quoted empty segments', ['> ```json', '> [', '>', '>', '> ]', '> ```'], [], '\n', [
            ['empty line inside prefix', 2, 1], ['another empty line inside prefix', 3, 1],
        ]],
        ['quoted unfinished object', ['> ```json', '> [', '>    {', '>', '> ```'], [], '\n', [
            ['incomplete last segment end', 3, 0],
        ]],
        ['configured root at opening prefix', array, [], '\n', [arrayProbes[0]], 7],
        ['shifted configured root at opening prefix', array, ['hello 💡', ''], '\n', [arrayProbes[0]], 7],
        ['stored CR at overlay cutoff', array, ['aaaaaaaaa\r', ''], '\n', [arrayProbes[2]], undefined, true],
        ['raw CRLF at overlay cutoff', array, ['aaaaaaaaa\r', ''], '\n', [arrayProbes[2]]],
        ['plain array control', ['```json', '[', '  1', ']', '```'], [], '\n', [
            ['array start', 1, 0], ['inside JSON', 2, 0], ['closing delimiter', 3, 0], ['closing fence', 4, 0],
        ]],
    ]) {
        const language = rootIndent === undefined ? jsonLanguage : jsonLanguage.configure({props: [
            indentNodeProp.add({JsonText: () => rootIndent}),
        ]});
        const host = markdown({codeLanguages: name => name === 'json' ? language : null});
        const storedLines = stored ? [...lead, ...lines] : undefined;
        const source = [...lead, ...lines].join(lineBreak);
        const doc = stored ? Text.of(storedLines) : source;
        const byteAt = stored ? pos => Buffer.byteLength(source.slice(0, pos)) : projectedOffsets(source).byteAt;
        const create = anchor => EditorState.create({doc, selection: {anchor},
            extensions: [host, lineBreak === '\r\n' ? EditorState.lineSeparator.of(lineBreak) : []]});
        const initial = create(0);
        const regions = jsonLanguage.findRegions(initial).map(({from, to}) => [byteAt(from), byteAt(to)]);
        assert.equal(regions.length > 1, name !== 'plain array control');
        const results = probes.map(([probe, line, col]) => {
            const pos = initial.doc.line(lead.length + line + 1).from + col;
            // Inspect the tree on a separate state so that it does not warm Lezer's
            // mutable resolve cache before the editor queries or command.
            const tree = syntaxTree(create(pos));
            const stack = [];
            for (let layer = tree.resolveStack(pos); layer; layer = layer.next) stack.push(layer.node.name);
            const left = tree.resolveInner(pos, -1).name;
            const column = getIndentation(create(pos), pos);
            const simulated = getIndentation(new IndentContext(create(pos), {simulateBreak: pos}), pos);
            const view = {state: create(pos), dispatch() { throw Error('unexpected Markdown continuation'); }};
            assert.equal(insertNewlineContinueMarkup(view), false, probe);
            let transaction;
            assert(insertNewlineAndIndent({state: create(pos), dispatch(tr) { transaction = tr; }}));
            // Map the accepted edit to the source bytes and preserve the separator.
            let output = Buffer.from(source);
            const edits = [];
            transaction.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                edits.push([byteAt(from), byteAt(to), insert.sliceString(0, insert.length, lineBreak)]);
            });
            for (const [from, to, insert] of edits.reverse()) {
                output = Buffer.concat([output.subarray(0, from), Buffer.from(insert), output.subarray(to)]);
            }
            output = output.toString();
            const selectionHead = transaction.newSelection.main.head;
            assert.equal(stored ? output : output.replaceAll('\r\n', '\n'), transaction.newDoc.toString());
            const head = stored ? Buffer.byteLength(output.slice(0, selectionHead)) : projectedOffsets(output).byteAt(selectionHead);
            return {probe, at: byteAt(pos), stack, left, column, simulated, output, head};
        });
        console.log(JSON.stringify({name, source, lineBreak, regions, probes: results, rootIndent, storedLines}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
