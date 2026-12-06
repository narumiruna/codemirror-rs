// node markdown_indented_code_geometry.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-indented-code-geometry-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {syntaxTree, ensureSyntaxTree} = await load('@codemirror/language');
    const {markdown, commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    const units = line => Array.from({length: line.length}, (_, i) => line.charCodeAt(i));
    const bounds = ({from, to}) => [from, to];
    for (const [name, lines, extended = false] of [
        ['shortest nonempty mount', ['>\t\t ']],
        ['reported quoted spaces', ['top', '', '>      ']],
        ['empty code text', ['>\t\t']],
        ['below four columns', ['>\t']],
        ['top-level whitespace', ['\t\t ']],
        ['bullet item', ['-      ']],
        ['ordered item inside a quote', ['> 1.      '], true],
        ['new quote inside a continuing quote', ['> text', '> >      ']],
        ['continuing quote alone does not start code', ['> text', '>      ']],
        ['blank continuation is not trailing code', ['>     <a/>', '>      ']],
        ['blank opener before more code', ['>      ', '>     <a/>']],
        ['empty slice before more code', ['>     ', '>     <a/>']],
        ['blank opener with a skipped line', ['>      ', '>   ', '>     <a/>']],
        ['stored CR and lone surrogate', ['# \ud800', '', '>     \r ', '>     <a/>']],
        ['stored CR immediately after the marker', ['>\r     ', '>     <a/>']],
        ['stored LF immediately after the marker', ['>\n     ']],
        ['list opener before more code', ['-      ', '      <a/>']],
        ['list opener across an empty line', ['-      ', '', '       x']],
        ['ordered opener across quoted blank lines', ['> 12)      ', '>\t', '>  ',
            '>          <a/>', '>          <b/>', '> 13) end'], true],
        ['nested opener across multiple blank lines', ['- 1.     ', '', ' ', '         x']],
        ['ordered interruption exposes a blank opener', ['1. text', '   2.      ', '',
            '           x', '   3. end', '2. end']],
        ['tabbed opener and continuation', ['-\t\t', '', ' \t\t<x/>']],
        ['short padded opener before code', ['-    ', '', '       x']],
        ['bare bullet stays separate', ['-', '', '       x']],
        ['bare ordered marker before code', ['1.', '', '       x']],
        ['less-indented code stays outside the list', ['1234)      ', '', '    <a/>', '          x']],
        ['dedented code starts a separate block', ['1234)      ', '', '           x', '    <a/>']],
        ['less-indented line ends the rejoined block', ['-      ', '', '       x', '    y']],
        ['missing quote prefix keeps the blocks separate', ['> -      ', '', '>        x']],
        ['separate item is not continuation', ['-      ', '-     <a/>']],
        ['blank opener outside later paragraph', ['>      ', '> text', '', 'after']],
    ]) {
        const base = extended ? markdownLanguage : commonmarkLanguage;
        const state = EditorState.create({doc: Text.of(lines), extensions: markdown({
            base, defaultCodeLanguage: xmlLanguage,
        })});
        const tree = ensureSyntaxTree(state, state.doc.length, 1000);
        assert.equal(tree, syntaxTree(state));
        const nodes = [], mounts = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            nodes.push([depth++, node.name, ...bounds(node)]);
            const mount = node.tree?.prop(NodeProp.mounted);
            if (mount) mounts.push([node.name, ...bounds(node), mount.tree.type.name, mount.tree.length,
                mount.overlay.map(({from, to}) => [node.from + from, node.from + to])]);
        }, leave() { depth--; }});
        const regions = xmlLanguage.findRegions(state).map(bounds);
        const active = Array.from({length: state.doc.length + 1}, (_, at) => [-1, 1]
            .map(side => xmlLanguage.isActiveAt(state, at, side) ? 'X' : '-').join('')).join('');
        emit({name, lines: lines.map(units), extended, nodes, mounts, regions, active});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
