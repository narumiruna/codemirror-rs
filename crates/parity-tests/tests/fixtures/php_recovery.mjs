// node crates/parity-tests/tests/fixtures/php_recovery.mjs [archive-root]
// The loader checks SHA-512 for each archive, including transitive dependencies.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-php-recovery.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2] ?? root), root);
    const {php} = await load('@codemirror/lang-php');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, getIndentation, syntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const styles = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    styles.set(tags.special(tags.propertyName), 'propertyName.special');
    styles.set(tags.function(tags.definition(tags.variableName)), 'variableName.definition.function');
    styles.set(tags.function(tags.variableName), 'variableName.function');
    styles.set(tags.function(tags.propertyName), 'propertyName.function');

    function snapshot(state, source) {
        const {byteAt, units} = projectedOffsets(source);
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const nodes = [], parents = [], highlights = [], lines = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const parent = parents.at(-1) ?? null;
            parents.push(nodes.length);
            nodes.push([node.name, byteAt(node.from), byteAt(node.to), parent]);
        }, leave() { parents.pop(); }});
        const outer = tree.prop(NodeProp.mounted)?.overlay.map(({from, to}) => [byteAt(from), byteAt(to)]);
        highlightTree(tree, {style(list) {
            const names = list.map(tag => styles.get(tag));
            assert(names.every(Boolean));
            return names.join(' ') || null;
        }}, (from, to, style) => highlights.push([byteAt(from), byteAt(to), style]));
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            const fold = foldable(state, from, to);
            lines.push([getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return {nodes, outer: outer ?? null, highlights, lines};
    }

    const cases = [
        ['array-before-semicolon', true, 'echo 1;\n$x = [;', '$x = [', ']'],
        ['eof-semicolon', true, "echo 'é🙂'", null, ';'],
        ['eof-array', true, '$x = [\r\n  1,\r\n  2,\r\n', null, '];'],
        ['eof-block', true, 'if ($ok) {\r\n  echo "é $x";\r\n', null, '}'],
        ['eof-nested', true, 'function greet($x) {\r\n  echo run(\r\n    "🙂",\r\n', null, '); }'],
        ['eof-string', true, 'echo "é $user', null, '";'],
        ['eof-binary', true, '$x = 1 +', null, ' 2;'],
        ['eof-template', false, '<main>\r\n  <b>é🙂</b>\r\n  <?php if ($ok) {\r\n    echo $x;\r\n', null, '}'],
        ['unfinished-call-in-template', false, '<main>\r\n  <?= run("é🙂" ?>\r\n  <b>ok</b>\r\n</main>', '"é🙂"', ')'],
        ['missing-operand-in-template', false, '<main>\r\n  <?= $x + ?>\r\n  <b>é🙂</b>\r\n</main>', '$x +', ' 1'],
        ['missing-semicolon-in-template', false, '<main>\r\n  <?php echo "é🙂"\r\n    echo 2 ?>\r\n  <b>ok</b>\r\n</main>', '"é🙂"', ';'],
    ];
    const pin = name => {
        const {version, integrity} = pins.get(name);
        return {version, integrity};
    };
    const parserPins = Object.fromEntries(['@codemirror/lang-php', '@lezer/php', '@lezer/lr']
        .map(name => [name, pin(name)]));
    for (const [label, plain, source, anchor, insert] of cases) {
        const create = doc => EditorState.create({doc, extensions: php({plain})});
        const state = create(source);
        const before = snapshot(state, source);
        assert(before.nodes.some(([name]) => name === '⚠'), label);
        const editor = state.doc.toString();
        const start = anchor !== null ? editor.indexOf(anchor) : editor.length;
        assert(start >= 0, label);
        const from = start + (anchor?.length ?? 0);
        const {byteAt} = projectedOffsets(source);
        const transaction = state.update({changes: {from, insert}});
        const updated = projectInput(source, transaction);
        const after = snapshot(transaction.state, updated);
        assert(after.nodes.every(([name]) => name !== '⚠'), label);
        assert.deepEqual(after, snapshot(create(updated), updated), label);
        const undone = transaction.state.update({changes: {from, to: from + insert.length}}).state;
        assert.deepEqual(snapshot(undone, source), before, label);
        console.log(JSON.stringify({label, plain, source, before,
            edit: [byteAt(from), insert], after, pins: parserPins}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
