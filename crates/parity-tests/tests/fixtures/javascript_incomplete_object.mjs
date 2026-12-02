// Verify with Node and the local SHA-512-pinned npm archives:
// node crates/parity-tests/tests/fixtures/javascript_incomplete_object.mjs <archive-root>
// Add --emit to regenerate the JSONL fixture.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'javascript-incomplete-object.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {javascript} = await load('@codemirror/lang-javascript');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, indentUnit} = await load('@codemirror/language');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    const highlighter = tagHighlighter([
        {tag: tags.propertyName, class: 'propertyName'},
        {tag: tags.definition(tags.propertyName), class: 'propertyName.definition'},
        {tag: tags.definition(tags.variableName), class: 'variableName.definition'},
    ]);
    const cases = [
        ['initializer', 'js', 'const model = {\r\n\t𐐀', ': 1};', '𐐀'],
        ['nested argument', 'js', 'function run(x) {\n\treturn call({outer: {\n\t\titem', ': x}});}', 'item'],
        ['trailing comment', 'js', 'const model = {\n\titem /* 😀 */', ': icon};', 'item'],
        ['typed initializer', 'ts', 'function render<T>(x: T) {\r\n\tconst model: T = {\r\n\t\tnáme', ': x};}', 'náme'],
        ['grouped object', 'jsx', 'const icon = <X label="😀" />;\r\nconst content = (\r\n  {title', ': icon});', 'title'],
        ['generic arrow body', 'tsx', 'const build = <T,>(x: T) => (\r\n  {item', ': <Card value={x} />});', 'item'],
        ['binding pattern', 'js', 'let {\r\n\titem', '} = props;', 'item'],
        ['already has a value', 'js', 'const model = {\n\ttitle: "😀"', '};', 'title'],
        ['JSX spread attribute', 'tsx', 'const view = <Panel {...{\r\n\titem', ': <Glyph />}} />;', 'item'],
    ];
    const rows = [];
    for (const [name, mode, prefix, suffix, property] of cases) {
        const source = prefix + suffix;
        const extensions = [javascript({typescript: mode.startsWith('ts'), jsx: mode.endsWith('x')}),
            indentUnit.of('   '), EditorState.tabSize.of(5)];
        const create = doc => EditorState.create({doc, extensions});
        const from = prefix.replaceAll('\r\n', '\n').length;
        const probeAt = prefix.replaceAll('\r\n', '\n').lastIndexOf(property);
        function capture(raw, state) {
            const {byteAt} = projectedOffsets(raw);
            const tree = ensureSyntaxTree(state, state.doc.length, 1000);
            assert(tree);
            const nodes = [];
            let depth = 0;
            tree.iterate({
                enter: node => nodes.push([depth++, node.name, byteAt(node.from), byteAt(node.to)]),
                leave: () => depth--,
            });
            const lines = Array.from({length: state.doc.lines}, (_, i) => {
                const {from, to} = state.doc.line(i + 1);
                const fold = foldable(state, from, to);
                return [getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null];
            });
            const styles = [];
            const end = probeAt + property.length;
            assert.equal(state.sliceDoc(probeAt, end), property);
            highlightTree(tree, highlighter, (from, to, style) => {
                styles.push([byteAt(from), byteAt(to), style]);
            }, probeAt, end);
            return {nodes, lines, styles};
        }
        let raw = source, state = create(raw);
        const states = [{edit: null, ...capture(raw, state)}];
        for (const [to, insert] of [[state.doc.length, ''], [from, suffix]]) {
            const {byteAt} = projectedOffsets(raw);
            const edit = [byteAt(from), byteAt(to), insert];
            const transaction = state.update({changes: {from, to, insert}});
            raw = projectInput(raw, transaction);
            state = transaction.state;
            const snapshot = capture(raw, state);
            assert.deepEqual(snapshot, capture(raw, create(raw)), name);
            states.push({edit, ...snapshot});
        }
        assert.equal(raw, source);
        assert(states[1].nodes.some(node => node[1] === '⚠'), name);
        assert(!states[0].nodes.some(node => node[1] === '⚠'), name);
        rows.push({name, mode, source, probe: [Buffer.byteLength(prefix.slice(0, prefix.lastIndexOf(property))),
            Buffer.byteLength(property)], states});
    }
    const output = rows.map(row => JSON.stringify(row)).join('\n') + '\n';
    if (process.argv.includes('--emit')) process.stdout.write(output);
    else {
        assert.equal(output, readFileSync(new URL('javascript_incomplete_object.jsonl', import.meta.url), 'utf8'));
        console.log(`${rows.length} pinned sequences, ${rows.flatMap(row => row.states).length} snapshots matched`);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
