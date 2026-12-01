// node crates/parity-tests/tests/fixtures/html_open_tag_punctuation.mjs <pinned-archive-directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'html-open-tag-punctuation-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {html} = await load('@codemirror/lang-html');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {IterMode, NodeProp} = await load('@lezer/common');
    assert(!existsSync(join(scratch, 'archives')), 'all archives must be local');

    function snapshot(state, source) {
        const {byteAt} = projectedOffsets(source);
        const rows = [], mounts = [];
        let depth = 0;
        syntaxTree(state).iterate({mode: IterMode.IgnoreMounts, enter(node) {
            rows.push([depth++, node.name, byteAt(node.from), byteAt(node.to)]);
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            if (mount.overlay) assert.equal(mount.overlay.length, 1);
            const [{from, to}] = mount.overlay ?? [{from: 0, to: node.to - node.from}];
            mounts.push([mount.tree.type.name, byteAt(node.from + from), byteAt(node.from + to)]);
        }, leave() { depth--; }});
        const folds = Array.from({length: state.doc.lines}, (_, index) => {
            const {from, to} = state.doc.line(index + 1);
            const fold = foldable(state, from, to);
            return fold ? [byteAt(fold.from), byteAt(fold.to)] : null;
        });
        return {rows, mounts, folds};
    }

    for (const matchClosingTags of [true, false]) {
        for (const selfClosingTags of [false, true]) {
            const extensions = html({matchClosingTags, selfClosingTags});
            const create = doc => EditorState.create({doc, extensions});
            for (const [name, left, removed, insert, right] of [
                ['slash before style attribute', '舟😀\r\n<main>\r\n  <section inert \t', '', '/ ', 'style="color:red">\r\n    x &amp; y\r\n  </section>\r\n</main>'],
                ['orphan double quote after a quoted value', '<div style="color:blue" ', '', '"x" ', 'onclick="go()">\n  <b>y</b>\n</div>'],
                ['orphan single quote before a void element attribute', '<input disabled ', '', "'x' ", 'style="color:red"><b>tail</b>'],
                ['orphan equals after a complete value', '<section id="x"', '', '=y ', 'style="color:red">\n  content\n</section>'],
                ['form feed after an unquoted value', '<section n=2 ', '', '\f', 'style="color:red">\n  text\n</section>'],
                ['split slash delimiter', '<slot ', '/>', '/ >', '\n  <b>text</b>'],
                ['slash in a foreign attribute list', '<svg>\n  <path ', '', '/ ', 'style="fill:red">\n    text\n  </path>\n</svg>'],
                ['slash before optional sibling', '<ol>\n  <li n=2 ', '', '/ ', 'style="color:red">first\n  <li>second\n</ol>'],
                ['slash at end of file', '<section inert \t', '>', '/', ''],
                ['slash stays in an unquoted value', '<section style=color:red', '', '/', '>\n  content\n</section>'],
            ]) {
                const source = left + removed + right, broken = left + insert + right;
                const from = projectedOffsets(left).units;
                const original = create(source);
                const changed = original.update({changes: {from, to: from + removed.length, insert}}).state;
                const repaired = changed.update({changes: {from, to: from + insert.length, insert: removed}}).state;
                const before = snapshot(original, source), after = snapshot(changed, broken);
                assert.deepEqual(after, snapshot(create(broken), broken), name);
                assert.deepEqual(before, snapshot(repaired, source), name);
                console.log(JSON.stringify({name, matchClosingTags, selfClosingTags, source,
                    at: Buffer.byteLength(left), removed, insert, before, after}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
