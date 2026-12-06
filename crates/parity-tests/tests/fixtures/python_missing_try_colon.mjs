// node crates/parity-tests/tests/fixtures/python_missing_try_colon.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'python-missing-try-colon-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {localCompletionSource, python} = await load('@codemirror/lang-python');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {foldable, forceParsing, getIndentation, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const create = doc => EditorState.create({doc, extensions: [python(), indentUnit.of('    ')]});

    function uniqueIndex(text, needle) {
        const at = text.indexOf(needle);
        assert(at >= 0 && text.indexOf(needle, at + 1) === -1, needle);
        return at;
    }

    function snapshot(state, source, missingAt) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const nodes = [], errors = [];
        tree.iterate({enter(node) {
            nodes.push([node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) {
                errors.push([node.from, node.to, node.node.parent?.name, node.node.parent?.parent?.name]);
            }
        }});
        assert.deepEqual(errors, missingAt == null ? [] : [[missingAt, missingAt, 'Body', 'TryStatement']]);
        const lines = Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return [byteAt(from), getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null];
        });
        const doc = state.doc.toString();
        const completions = ['use(value', 'return seed', 'tail = root'].map(needle => {
            const pos = uniqueIndex(doc, needle) + needle.length;
            const result = localCompletionSource(new CompletionContext(state, pos, false));
            assert(result, needle);
            return [byteAt(pos), byteAt(result.from), result.options.map(o => [o.label, o.type])];
        });
        return {nodes, lines, completions, errorAt: missingAt == null ? null : byteAt(missingAt)};
    }

    for (const [name, suite, header, separator] of [
        ['try', ['    try:', '        value = seed', '        use(value)', '    except:', '        pass'], '\n    try', '\n'],
        ['except', ['    try:', '        work()', '    except Problem as issue:', '        value = issue', '        use(value)'], '\n    except Problem as issue', '\n'],
        ['except*', ['    try:', '        work()', '    except* Problems as group: # 🐍', '        value = group', '        use(value)'], '\n    except* Problems as group', '\r\n'],
        ['else', ['    try:', '        work()', '    except Problem:', '        pass', '    else:', '        value = seed', '        use(value)'], '\n    else', '\n'],
        ['finally', ['    try:', '        work()', '    finally:', '        # cleanup', '        value = seed', '        use(value)'], '\n    finally', '\n'],
    ]) {
        const source = ['# 🐍', 'root = 1', 'def café(seed):', ...suite, '    return seed', 'tail = root'].join(separator);
        const initial = create(source);
        const before = snapshot(initial, source);
        const from = uniqueIndex(initial.doc.toString(), header) + header.length;
        assert.equal(initial.doc.sliceString(from, from + 1), ':');
        const {byteAt} = projectedOffsets(source);
        const deletion = initial.update({changes: {from, to: from + 1}});
        const damaged = projectInput(source, deletion);
        const at = deletion.newDoc.lineAt(from).to;
        const after = snapshot(deletion.state, damaged, at);
        assert.deepEqual(after, snapshot(create(damaged), damaged, at));
        const restore = deletion.state.update({changes: {from, insert: ':'}});
        assert.equal(projectInput(damaged, restore), source);
        assert.deepEqual(snapshot(restore.state, source), before);
        console.log(JSON.stringify({name, source, colon: byteAt(from), before, after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
