// node crates/parity-tests/tests/fixtures/projected_html_json_ranges.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'projected-html-json-ranges-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {html} = await load('@codemirror/lang-html');
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    const {php} = await load('@codemirror/lang-php');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {IterMode, NodeProp} = await load('@lezer/common');
    function observe(state, byteAt) {
        const outer = ensureSyntaxTree(state, state.doc.length, 5000).prop(NodeProp.mounted);
        let nested;
        outer.tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            if (node.name === 'ScriptText') {
                assert(!nested);
                nested = [outer.overlay[0].from + node.from, node.tree.prop(NodeProp.mounted).tree];
            }
        }});
        assert(nested);
        const [origin, tree] = nested;
        const rows = [];
        let depth = 0;
        tree.iterate({
            enter(node) { rows.push([depth++, node.name, byteAt(origin + node.from), byteAt(origin + node.to)]); },
            leave() { depth--; },
        });
        return rows;
    }
    for (const [host, gap, withBase] of [
        ['jinja', '{{ title }}', base => jinja({base})],
        ['liquid', '{{ title }}', base => liquid({base})],
        ['php', '<?php echo "😀"; ?>', base => php({baseLanguage: base.language})],
    ]) {
        const longGap = gap.replace(' ', ' '.repeat(36));
        for (const [name, body, strict, stored = false] of [
            ['recover before and across a gap', `[t${gap}:]`, false],
            ['gap crosses the recovery lookahead threshold', `[x"a${longGap}x]`, false],
            ['skip a gap within a token', `\r\n{"clé":"😀${gap}星"}`, true],
            ['strict error after a gap', `[\r\n"é😀",${gap}undefined]`, true],
            ['retained CR before a stored break', `[x"a${longGap}x\r\n]`, false, true],
        ]) {
            const source = `漢😀\r\n<script type="application/json">${body}</script>`;
            const base = html({nestedLanguages: [{tag: 'script', attrs: a => a.type === 'application/json',
                parser: jsonLanguage.configure({strict}).parser}]});
            const {byteAt} = stored ? {byteAt: at => Buffer.byteLength(source.slice(0, at))}
                : projectedOffsets(source);
            let state, result;
            try {
                const doc = stored ? Text.of(source.split('\n')) : source;
                state = EditorState.create({doc, extensions: withBase(base)});
                result = {rows: observe(state, byteAt)};
            } catch (error) {
                assert(error instanceof SyntaxError);
                result = {error: byteAt(+/^No parse at (\d+)$/.exec(error.message)[1])};
            }
            console.log(JSON.stringify({host, name, strict, source, stored, ...result}));
            if (name === 'recover before and across a gap') {
                const from = state.doc.toString().indexOf(gap);
                const to = from + gap.length;
                const insert = host === 'php' ? '<?php echo "🧪longer"; ?>' : '{{ longer_title }}';
                const tx = state.update({changes: {from, to, insert}});
                const edited = projectInput(source, tx);
                const rows = observe(tx.state, projectedOffsets(edited).byteAt);
                assert.deepEqual(observe(state, byteAt), result.rows);
                console.log(JSON.stringify({host, name: 'edit within the template gap', strict,
                    source: edited, previous: source, retained: result.rows,
                    edit: [byteAt(from), byteAt(to), insert], rows}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
