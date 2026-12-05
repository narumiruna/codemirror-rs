// From the repository root, with Node 22.14+ and the pinned npm archives:
// node crates/parity-tests/tests/fixtures/scss_empty_declaration.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive root');
const root = mkdtempSync(join(tmpdir(), 'cm-scss-empty-declaration.'));
try {
    const {load, installed, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const keys = ['display', 'width'];
    globalThis.document = {body: {style: Object.fromEntries(keys.map(key => [key, '']))}};
    console.log(JSON.stringify({keys, packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));

    const support = sass();
    const create = doc => EditorState.create({doc, extensions: support});
    function inspect(state, source, valuePos, explicit) {
        const {units, byteAt} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.equal(tree?.length, units);
        const errors = [];
        tree.iterate({enter(node) {
            if (node.type.isError) {
                const {parent} = node.node;
                const next = parent.nextSibling;
                errors.push([parent.name, byteAt(node.from), byteAt(node.to), next.name, byteAt(next.from)]);
            }
        }});
        function complete(pos, explicit, label) {
            const sources = state.languageDataAt('autocomplete', pos);
            assert.deepEqual(sources, [sassCompletionSource]);
            const result = sources[0](new CompletionContext(state, pos, explicit));
            const item = result?.options.find(option => option.label === label);
            assert.ok(item, `expected ${label} at ${pos}`);
            return [byteAt(pos), explicit, byteAt(result.from), result.to ?? null,
                item.label, item.type, item.apply ?? null];
        }
        const displayPos = state.doc.toString().indexOf('display:');
        assert.ok(displayPos >= 0);
        return {errors, completion: [complete(valuePos, explicit, 'auto'),
            complete(displayPos + 'display'.length, false, 'display')]};
    }

    function replay(name, source, delimiter) {
        let state = create(source);
        const pos = state.doc.toString().indexOf('auto');
        const {byteAt} = projectedOffsets(source);
        assert.ok(pos >= 0);
        function row(step, change, missing) {
            const result = inspect(state, source, pos + (missing ? 0 : 4), missing);
            assert.deepEqual(result, inspect(create(source), source, pos + (missing ? 0 : 4), missing));
            const end = Buffer.from(source).indexOf(delimiter, byteAt(pos));
            assert.ok(end > byteAt(pos));
            assert.deepEqual(result.errors, missing ? [['Declaration', end, end, delimiter, end]] : []);
            assert.deepEqual(result.completion[0].slice(2), [byteAt(pos), null, 'auto', 'keyword', null]);
            assert.deepEqual(result.completion[1].slice(3), [null, 'display', 'property', 'display: ']);
            console.log(JSON.stringify({name, step, source, change, ...result}));
            return result.completion[0];
        }
        function edit(from, to, insert) {
            const offsets = projectedOffsets(source);
            const change = [offsets.byteAt(from), offsets.byteAt(to), insert];
            const update = state.update({changes: {from, to, insert}});
            source = projectInput(source, update);
            state = update.state;
            return change;
        }
        row('complete', null, false);
        const offer = row('empty', edit(pos, pos + 4, ''), true);
        row('restored', edit(pos, pos, offer[4]), false);
    }

    replay('CRLF block semicolon', '// 🦀\r\n.水 {\r\n  width:  auto ;\r\n  display: grid;\r\n}', ';');
    replay('LF block closer after a comment', '.🦀 {\n  width:  auto /* 水 */}\n.next { display: grid; }', '}');
    replay('LF top-level semicolon', '// 🦀\n$size:  auto ;\n.水 { display: grid; }', ';');
} finally {
    rmSync(root, {recursive: true, force: true});
}
