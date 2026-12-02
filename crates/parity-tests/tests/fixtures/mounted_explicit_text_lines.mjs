// node crates/parity-tests/tests/fixtures/mounted_explicit_text_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-mounted-explicit-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const {IterMode, MountedTree} = await load('@lezer/common');
    const modes = {
        markdown: markdown({codeLanguages: name => name === 'yaml' ? yamlLanguage : null}),
        frontmatter: yamlFrontmatter({content: yamlLanguage}),
    };
    const separator = '||';
    function snapshot(state) {
        const source = state.doc.toString();
        const byte = pos => Buffer.byteLength(source.slice(0, pos));
        const nodes = [], mounts = [], comments = [];
        const tree = syntaxTree(state);
        tree.iterate({mode: IterMode.IgnoreMounts | IterMode.IgnoreOverlays, enter(node) {
            nodes.push([node.name, byte(node.from), byte(node.to)]);
            const mount = node.tree && MountedTree.get(node.tree);
            if (mount) {
                const ranges = mount.overlay ?? [{from: 0, to: node.to - node.from}];
                mounts.push(ranges.map(({from, to}) => [byte(node.from + from), byte(node.from + to)]));
            }
        }});
        highlightTree(tree, {style: styles => styles.includes(tags.lineComment) ? 'comment' : null},
            (from, to) => comments.push([byte(from), byte(to)]));
        return {nodes, mounts, comments};
    }
    for (const [name, mode, lines, beforeText, insert] of [
        ['fence with content CR', 'markdown', ['```yaml', '# é😀\r', 'root: yes', '```'], 'yes', 'false'],
        ['quoted fence with content CR', 'markdown', ['> ```yaml', '> # é😀\r', '> root: yes', '> ```'], 'yes', 'false'],
        ['frontmatter markers with content CR', 'frontmatter', ['---\r', 'title: é😀', '---\r', '# note\r', 'root: yes'], 'yes', 'false'],
        ['frontmatter markers after content LF', 'frontmatter', ['---\ntitle: é😀\n---\n# note', 'root: yes'], 'yes', 'false'],
    ]) {
        const extensions = [modes[mode], EditorState.lineSeparator.of(separator)];
        const state = EditorState.create({doc: Text.of(lines), extensions});
        const before = snapshot(state);
        assert.deepEqual(before, snapshot(EditorState.create({doc: lines.join(separator), extensions})));
        const prefix = state.doc.toString().split(beforeText, 1)[0];
        const from = prefix.length, to = from + beforeText.length;
        const edit = [Buffer.byteLength(prefix), Buffer.byteLength(prefix + beforeText), insert];
        const after = snapshot(state.update({changes: {from, to, insert}}).state);
        console.log(JSON.stringify({name, mode, lines, separator, before, edit, after}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
