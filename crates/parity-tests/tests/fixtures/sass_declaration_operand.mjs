// From the repository root, with Node 22.14+ and the pinned npm archives:
// node crates/parity-tests/tests/fixtures/sass_declaration_operand.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive root');
const root = mkdtempSync(join(tmpdir(), 'cm-sass-declaration-operand.'));
try {
    const {load, installed, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const names = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function')
        .map(([name, tag]) => [tag.id, name]));
    names.set(tags.special(tags.variableName).id, 'variableName.special');
    const highlighter = {style(found) {
        if (!found.length) return null;
        assert.equal(found.length, 1);
        assert.ok(names.has(found[0].id));
        return names.get(found[0].id);
    }};
    const keys = ['display', 'width', 'height'];
    globalThis.document = {body: {style: Object.fromEntries(keys.map(key => [key, '']))}};
    console.log(JSON.stringify({keys, packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));

    function snapshot(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.equal(tree?.length, units);
        const nodes = [], highlights = [], errors = [], lines = [];
        let depth = 0;
        tree.iterate({enter(n) {
            const from = byteAt(n.from), to = byteAt(n.to);
            nodes.push([n.name, from, to, depth++]);
            if (n.type.isError) errors.push([n.node.parent.name, from, to]);
        }, leave() { depth--; }});
        highlightTree(tree, highlighter, (from, to, tag) => highlights.push([byteAt(from), byteAt(to), tag]));
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            const fold = foldable(state, from, to);
            lines.push([getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        const prefix = '  dis';
        const start = state.doc.toString().indexOf(prefix);
        assert.ok(start >= 0);
        const pos = start + prefix.length;
        const sources = state.languageDataAt('autocomplete', pos);
        assert.deepEqual(sources, [sassCompletionSource]);
        const result = sources[0](new CompletionContext(state, pos, false));
        assert.ok(result?.options.some(({label}) => label === 'display'));
        const completion = [byteAt(pos), byteAt(result.from), result.options.map(({label, type}) => [label, type])];
        return {nodes, highlights, errors, lines, completion};
    }

    function replay(name, indented, source, trivia) {
        const support = sass({indented});
        const create = doc => EditorState.create({doc, extensions: support});
        let state = create(source);
        const pos = state.doc.toString().indexOf('2px');
        assert.ok(pos >= 0 && state.doc.toString().indexOf('2px', pos + 1) === -1);
        const from = projectedOffsets(source).byteAt(pos);
        const boundary = from + Buffer.byteLength(trivia);
        function row(step, change, errors) {
            const result = snapshot(state, source);
            assert.deepEqual(result, snapshot(create(source), source));
            assert.deepEqual(result.errors, errors);
            delete result.errors;
            console.log(JSON.stringify({name, step, indented, source, change, ...result}));
        }
        function edit(to, insert) {
            const end = projectedOffsets(source).byteAt(to);
            const update = state.update({changes: {from: pos, to, insert}});
            source = projectInput(source, update);
            state = update.state;
            return [from, end, insert];
        }
        row('complete', null, []);
        row('missing operand', edit(pos + 3, ''), [['BinaryExpression', boundary, boundary]]);
        row('restored', edit(pos, '2px'), []);
    }

    replay('SCSS semicolon in a block', false,
        '// 🦀\r\n.card {\r\n  width: 1px + 2px;\r\n  display: grid;\r\n}\r\n.next { width: 3px; }', '');
    replay('SCSS block closer after a comment', false,
        '.card {\n  width: 1px + 2px /* 水 */}\n.next {\n  display: grid;\n}', ' /* 水 */');
    replay('indented Sass CRLF followed by declarations', true,
        '// 🦀\r\n.card\r\n  width: 1px + 2px\r\n  display: grid\r\n.next\r\n  height: 3px', '');
    replay('indented Sass CRLF followed by dedent', true,
        '// 🦀\r\n.card\r\n  width: 1px + 2px\r\n.next\r\n  display: grid', '');
    replay('SCSS top-level variable declaration', false,
        '$width: 1px + 2px;\n.next {\n  display: grid;\n}', '');
} finally {
    rmSync(root, {recursive: true, force: true});
}
