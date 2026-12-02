// node crates/parity-tests/tests/fixtures/html_nonfinal_attribute_recovery.mjs <local-pinned-archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'html-nonfinal-attribute-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {html, htmlCompletionSource} = await load('@codemirror/lang-html');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {IterMode, NodeProp} = await load('@lezer/common');
    assert(!existsSync(join(scratch, 'archives')), 'all archives must be local');

    function observe(state, source, probe) {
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
        const result = probe == null ? null : htmlCompletionSource(new CompletionContext(state, probe, false));
        const completion = result && [byteAt(result.from), byteAt(result.to ?? probe), result.options.map(
            option => [option.label, option.type, option.apply ?? null]
        )];
        return {rows, mounts, folds, completion};
    }

    const cases = [
        ['inline style and following event attribute', '舟😀\r\n<main>\r\n  <section style=\r\n    ', 'color:red\r\n    title="a > b &amp; c" onclick=draw()>\r\n      body\r\n  </section>\r\n</main>'],
        ['void tag and value suggestions', '<input type=', 'checkbox| disabled>tail'],
        ['form value suggestions', '<form method=', 'post| action=/submit>\n  body\n</form>'],
        ['script route', '<script type=', 'text/javascript defer>\n  draw();\n</script>'],
        ['script route suppressed', '<script type=', 'text/plain defer>\n  plain\n</script>'],
        ['style route', '<style lang=', 'css media=screen>\n  p {color: red}\n</style>'],
        ['raw textarea body', '<textarea data-mode=', 'text id=after>舟😀</textarea>'],
        ['foreign slash delimiter', '<svg><path style=', 'fill:red id=after /></svg>'],
        ['ordinary slash delimiter', '<div style=', 'color:red disabled />\n  <b>tail</b>'],
        ['boolean attributes', '<div dir=', 'rtl hidden inert>tail</div>'],
    ].flatMap(([name, left, right]) => ['< ', '='].map(stray => [name, left, stray, right]));
    cases.push(
        ['quoted value with following attribute', '<div dir=', '=\t', "'rtl| ' dir=auto>tail</div>"],
        ['final value control', '<div dir=', '< ', 'rtl| >tail</div>'],
        ['missing value before tag end', '<div dir=', '< ', '>tail</div>'],
    );

    for (const matchClosingTags of [true, false]) {
        for (const selfClosingTags of [false, true]) {
            const extensions = html({matchClosingTags, selfClosingTags});
            const create = doc => EditorState.create({doc, extensions});
            for (const [name, left, insert, marked] of cases) {
                const marker = marked.indexOf('|');
                const right = marked.replace('|', '');
                const source = left + right, broken = left + insert + right;
                const from = projectedOffsets(left).units;
                const probe = marker < 0 ? null : from + projectedOffsets(marked.slice(0, marker)).units;
                const changedProbe = probe == null ? null : probe + insert.length;
                const original = create(source);
                const changed = original.update({changes: {from, insert}}).state;
                const repaired = changed.update({changes: {from, to: from + insert.length}}).state;
                const before = observe(original, source, probe);
                const after = observe(changed, broken, changedProbe);
                assert.deepEqual(after, observe(create(broken), broken, changedProbe), name);
                assert.deepEqual(before, observe(repaired, source, probe), name);
                console.log(JSON.stringify({name, matchClosingTags, selfClosingTags, source,
                    at: Buffer.byteLength(left), insert,
                    probe: probe == null ? null : projectedOffsets(source).byteAt(probe), before, after}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
