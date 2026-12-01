// Replay: node crates/parity-tests/tests/fixtures/go_missing_selector_field.mjs ARCHIVES
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-go-missing-selector.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {go} = await load('@codemirror/lang-go');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {foldable, forceParsing, getIndentation, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const open = doc => EditorState.create({doc, extensions: [go(), EditorState.tabSize.of(8), indentUnit.of('    ')]});

    function capture(state, source, probes, expectMissing) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const nodes = [], errors = [];
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        let depth = 0;
        tree.iterate({enter(node) {
            nodes.push([depth++, node.type.id, node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) errors.push(node.node);
        }, leave() { depth--; }});
        assert.equal(errors.length, expectMissing ? 1 : 0);
        if (expectMissing) {
            const [error] = errors;
            assert.equal(error.from, error.to);
            assert.equal(error.parent.name, 'SelectorExpr');
            assert.equal(error.prevSibling.name, '.');
            assert.equal(error.from, error.parent.to);
            assert([',', ')'].includes(error.parent.nextSibling.name));
        }

        const indentation = [], folds = [];
        for (let i = 1; i <= state.doc.lines; i++) {
            const line = state.doc.line(i);
            indentation.push([byteAt(line.from), getIndentation(state, line.from)]);
            const fold = foldable(state, line.from, line.to);
            if (fold) folds.push([byteAt(line.from), byteAt(line.to), byteAt(fold.from), byteAt(fold.to)]);
        }
        const completions = probes.map(pos => {
            const [fixed, local] = state.languageDataAt('autocomplete', pos, -1);
            const cx = new CompletionContext(state, pos, true);
            const a = fixed(cx), b = local(cx);
            return [byteAt(pos), a ? byteAt(a.from) : null,
                b ? [byteAt(b.from), b.options.map(option => [option.label, option.type])] : null];
        });
        return [state, {nodes, indentation, folds, completions}];
    }

    function replay(name, marked) {
        const [before, field, rest] = marked.split('|');
        const [after, tail] = rest.split('^');
        const start = projectedOffsets(before).units;
        const later = start + field.length + projectedOffsets(after).units;
        let source = before + field + after + tail;
        let [state, data] = capture(open(source), source, [start, later], false);
        console.log(JSON.stringify({name, source, ...data}));
        for (const [step, to, insert] of [['delete field', start + field.length, ''], ['restore field', start, field]]) {
            const {byteAt} = projectedOffsets(source);
            const change = [byteAt(start), byteAt(to), insert];
            const tr = state.update({changes: {from: start, to, insert}});
            source = projectInput(source, tr);
            const probes = [start, later - field.length + insert.length];
            [state, data] = capture(tr.state, source, probes, !insert);
            assert.deepEqual(data, capture(open(source), source, probes, !insert)[1]);
            console.log(JSON.stringify({name: `${name}: ${step}`, change, ...data}));
        }
    }

    replay('selector before a call closer in a range loop',
        'func f() {\n  for k, v := range cat {\n    foo(k.|field|)\n  ^}\n}\n');
    replay('selector before a real argument comma',
        'func f() {\n  for k, v := range cat {\n    foo(k.|field|, 1^)\n  }\n}\n');
    replay('nested call argument',
        'func f() {\n  foo(wrap(k.|field|))\n  other(^)\n}\n');
    replay('selector inside an if block before a later declaration',
        'func f(k K) {\n  if cond {\n    foo(k.|field|)\n  }\n}\nvar x = 2^\n');
    replay('spaces after the selector dot',
        'func f() { for k := range cat { foo(k.|field|   ) ^} }');
    replay('Unicode receiver and mixed endings before a closing line',
        'package p\r\n// 😀\rfunc f(café Kind) {\r\n\tif cond {\r\n\t\tfoo(café.|field| \r\n\t\t)\r\n\t}\rvar later = 1\rfoo(later^)\r}\r');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
