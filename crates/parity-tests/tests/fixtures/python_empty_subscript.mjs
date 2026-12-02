// node crates/parity-tests/tests/fixtures/python_empty_subscript.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-empty-subscript.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {localCompletionSource, python} = await load('@codemirror/lang-python');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {history, undo, undoDepth} = await load('@codemirror/commands');
    const {forceParsing, getIndentation, indentOnInput, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const extensions = [python(), indentOnInput(), indentUnit.of('    '), history()];
    const create = (doc, anchor) => EditorState.create({doc, selection: {anchor}, extensions});

    function capture(state, source, needles, empty) {
        const {byteAt, units} = projectedOffsets(source);
        const view = {state, dispatch(tr) { this.state = tr.state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const nodes = [], errors = [];
        tree.iterate({enter(node) {
            nodes.push([node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) errors.push(node.node);
        }});
        const head = state.selection.main.head;
        assert.equal(errors.length, empty ? 1 : 0);
        if (empty) {
            const [error] = errors;
            assert.equal(error.from, head - 1);
            assert.equal(error.to, error.from);
            assert.equal(error.parent.name, 'MemberExpression');
            assert.equal(error.nextSibling.name, ']');
        }
        const text = state.doc.toString();
        const completions = needles.map(needle => {
            const index = text.indexOf(needle);
            assert(index >= 0 && text.indexOf(needle, index + 1) === -1, needle);
            const pos = index + needle.length;
            const result = localCompletionSource(new CompletionContext(state, pos, false));
            assert(result, needle);
            return [byteAt(pos), byteAt(result.from), result.options.map(o => [o.label, o.type])];
        });
        return {source, head: byteAt(head), indent: getIndentation(state, state.doc.lineAt(head).from),
            empty, nodes, completions};
    }

    const top = 'items = [1]\nanswer = items[\n          |\nafter = answer\n';
    const nested = '# 🐍\r\nroot = 1\r\ndef café(source):\r\n    value = source[ # 👋\r\n'
        + '            |\r\n    après = value\r\n    return après\r\ntail = root\r\n';
    for (const [name, template, needles, event = 'input.type', empty = true] of [
        ['empty multiline subscript', top, ['after = answer']],
        ['CRLF empty subscript in function with trailing comment', nested, ['return après', 'tail = root']],
        ['empty subscript inside call', 'result = f(items[|, 2)\nafter = result\n', ['after = result']],
        ['empty subscript at EOF', 'items = [1]\nanswer = items[\n          |', []],
        ['completed closer', top, ['after = answer'], 'input.complete'],
        ['pasted closer', top, ['after = answer'], 'input.paste'],
        ['nonempty subscript', top.replace('          |', '    0\n          |'), ['after = answer'], 'input.type', false],
        ['empty array', top.replace('answer = items[', 'answer = ['), ['after = answer'], 'input.type', false],
    ]) {
        const source = template.replace('|', '');
        const anchor = template.slice(0, template.indexOf('|')).replace(/\r\n/g, '\n').length;
        const initial = create(source, anchor);
        const tr = initial.update({...initial.replaceSelection(']'), userEvent: event});
        const result = projectInput(source, tr);
        const typed = capture(tr.state, result, needles, empty);
        assert.deepEqual(capture(create(result, tr.state.selection.main.head), result, needles, empty), typed);

        const view = {state: tr.state, dispatch: tr => { view.state = tr.state; }};
        assert.equal(undoDepth(view.state), 1);
        assert(undo(view));
        assert(view.state.doc.eq(initial.doc));
        assert.equal(view.state.selection.main.head, anchor);

        // Insert a real index, then delete it without going through indent-on-input.
        let fixed;
        if (empty) {
            const head = tr.state.selection.main.head;
            const fix = tr.state.update({changes: {from: head - 1, insert: '0'}});
            const repaired = projectInput(result, fix);
            fixed = capture(fix.state, repaired, needles, false);
            const remove = fix.state.update({changes: {from: head - 1, to: head}});
            assert.deepEqual(capture(remove.state, projectInput(repaired, remove), needles, true), typed);
        }
        console.log(JSON.stringify({name, source, head: projectedOffsets(source).byteAt(anchor), event, typed, fixed}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
