// node crates/parity-tests/tests/fixtures/markdown_structured_blocks.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(tmpdir(), 'cm-markdown-structured-blocks.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {IterMode, MountedTree} = await load('@lezer/common');
    const extension = markdown({codeLanguages: name => name === 'json' ? jsonLanguage : null});
    const separator = '||';
    const create = doc => EditorState.create({
        doc, extensions: [extension, EditorState.lineSeparator.of(separator)],
    });
    function byteAt(source, at) {
        assert(at >= 0 && at <= source.length);
        assert(!/[\uDC00-\uDFFF]/.test(source[at] ?? ''), `split surrogate at ${at}`);
        return Buffer.byteLength(source.slice(0, at));
    }
    function capture(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        const tree = syntaxTree(view.state);
        const source = state.doc.toString();
        const byte = at => byteAt(source, at);
        assert.equal(tree.length, source.length);
        const nodes = [], mounts = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts | IterMode.IgnoreOverlays,
            enter(node) {
                nodes.push([depth++, node.name, byte(node.from), byte(node.to)]);
                const mount = node.tree && MountedTree.get(node.tree);
                if (mount) {
                    const ranges = mount.overlay ?? [{from: 0, to: node.to - node.from}];
                    mounts.push([mount.tree.type.name, ranges.map(({from, to}) =>
                        [byte(node.from + from), byte(node.from + to)])]);
                }
            },
            leave() { depth--; },
        });
        return {nodes, mounts};
    }
    const fence = ['é😀', '```json', '[0]', '```'];
    const literal = fence.join('\n');
    for (const [name, lines, control] of [
        ['literal LF before fence', [literal, 'tail'], [...fence, 'tail']],
        ['literal CR before fence', [fence.join('\r'), 'tail']],
        ['literal CRLF before fence', [fence.join('\r\n'), 'tail']],
        ['literal LF before HTML', ['é😀\n\n<div>\nhello\n</div>', 'tail']],
        ['content LF in the leading fence indent', ['\n ```json', '[0]', '```', 'tail']],
        ['content CR in a list marker gap', ['-\ré😀', '- tail']],
        ['content LF behind an ATX heading', ['# é😀\ntext', 'tail']],
        ['literal LF before quote prefix', ['> é😀\n> prose', '> tail']],
        ['literal LF in a hard break', ['é😀\\\ntext', 'tail']],
        ['literal LF before a Setext underline', ['é😀\n*text*', '---\n ']],
        ['literal breaks inside a real fence', ['```json\r', '[0,\n1]', '```\r', 'tail']],
    ]) {
        const expected = capture(create(Text.of(lines)));
        assert.deepEqual(expected, capture(create(lines.join(separator))));
        const reindexed = control && capture(create(Text.of(control)));
        if (control) assert.notDeepEqual(expected, reindexed);
        console.log(JSON.stringify({name, separator, lines, expected, reindexed}));
    }

    const lines = ['# Before', '', literal, 'tail', '', '# Anchor', '', 'finish'];
    let state = create(Text.of(lines));
    const expected = capture(state);
    const edits = [];
    // Change just the line markers first. Then remove the JSON fence by making
    // its delimiters inline again, and do a byte edit before those delimiters.
    for (const [match, insert] of [[literal, fence], [literal, [literal]], ['é', ['漢字']]]) {
        const source = state.doc.toString();
        const from = source.indexOf(match), to = from + match.length;
        assert(from >= 0);
        state = state.update({changes: {from, to, insert: Text.of(insert)}}).state;
        const snapshot = capture(state);
        assert.deepEqual(snapshot, capture(create(state.doc)));
        edits.push({from: byteAt(source, from), to: byteAt(source, to), insert, expected: snapshot});
    }
    assert.deepEqual(expected, edits[1].expected);
    assert.notDeepEqual(expected, edits[0].expected);
    console.log(JSON.stringify({name: 'edit line markers and content', separator, lines, expected, edits}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
