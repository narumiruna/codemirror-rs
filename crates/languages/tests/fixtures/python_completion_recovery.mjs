// node python_completion_recovery.mjs <local npm archives> > python_completion_recovery.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'python-completion-recovery-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    assert.equal(pins.get('@codemirror/lang-python').version, '6.2.1');
    assert.equal(pins.get('@lezer/python').version, '1.1.20');
    assert.equal(pins.get('@lezer/lr').version, '1.4.13');
    const {localCompletionSource, python, pythonLanguage} = await load('@codemirror/lang-python');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const strict = pythonLanguage.parser.configure({strict: true});
    const separator = '::';
    const extensions = [EditorState.lineSeparator.of(separator), python()];
    const create = doc => EditorState.create({doc, extensions});
    const find = (source, needle) => {
        const at = source.indexOf(needle);
        assert(at >= 0 && at === source.lastIndexOf(needle), needle);
        return at;
    };
    function snapshot(state, needles) {
        const source = state.doc.toString(); // Stored breaks become LF; content units stay intact.
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, source.length, 5000));
        const tree = syntaxTree(view.state);
        assert.equal(tree.length, source.length);
        const nodes = [];
        let depth = 0;
        tree.iterate({
            enter(node) { nodes.push([depth++, node.name, node.from, node.to, node.type.isError]); },
            leave() { depth--; },
        });
        let strictOffset = null;
        try {
            strict.parse(source);
        } catch (error) {
            assert(error instanceof SyntaxError);
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match);
            strictOffset = Number(match[1]);
        }
        const positions = new Set(needles.map(needle => find(source, needle) + needle.length));
        positions.add(source.length);
        const queries = [...positions].map(at => [at, [false, true].map(explicit => {
            const result = localCompletionSource(new CompletionContext(view.state, at, explicit));
            return result && [result.from, result.to ?? null, result.filter !== false,
                result.options.map(({label, type}) => [units(label), type])];
        })]);
        const lines = Array.from({length: state.doc.lines}, (_, i) => units(state.doc.line(i + 1).text));
        return [view.state, {lines, nodes, strictOffset, queries}];
    }
    function replay(name, lines, removed, replacement, needles) {
        const doc = Text.of(lines);
        const from = find(doc.toString(), removed);
        const edit = (state, old, insert) => state.update({changes: {
            from, to: from + old.length, insert: Text.of([insert]),
        }}).state;
        const [before, start] = snapshot(create(doc), needles);
        const [changed, damaged] = snapshot(edit(before, removed, replacement), needles);
        const [, restored] = snapshot(edit(changed, replacement, removed), needles);
        assert.equal(start.strictOffset, null, name);
        assert.notEqual(damaged.strictOffset, null, name);
        assert(damaged.nodes.some(([, , , , error]) => error), name);
        assert.deepEqual(damaged, snapshot(create(changed.doc), needles)[1], name);
        assert.deepEqual(restored, start, name);
        console.log(JSON.stringify({name, separator: units(separator), start, damaged,
            edit: [from, from + removed.length, units(replacement)],
            restore: [from, from + replacement.length, units(removed)]}));
    }
    const prefix = ['# note 😀', 'root = 1'];
    const suffix = ['later = 2', 'query'];
    replay('nested keyword call', [...prefix,
        'out = f(1 + 2 * 3, key=g(a, b=x), a=[y, z])', ...suffix], '), a=[', ' a=[', ['b=x', 'later', 'quer']);
    replay('array within a call', [...prefix,
        'out = f((x, y), [p, q], {a: b, c: d}, arr[i:j])', ...suffix], '], {', ' {', ['[p, q', 'arr[i', 'quer']);
    replay('nested call at end of input', [...prefix,
        'out = call([read({a: f(arg)})], last=x)'], '})], ', ' ', ['f(ar', ' last', 'last=']);
    replay('comprehension with a wrong delimiter', [...prefix,
        'out = [f(x, key=1) for x in seq if x]', ...suffix], ' in seq', ' ) seq', ['for x', ' seq', 'quer']);

    // One stored line includes a content CR and LF, and both kinds of lone
    // surrogate. Also query an alias inside its surrogate pair.
    replay('parenthesized from import and stored units', ["header = '''line\r\n\ud800😀\udc00'''",
        '😀root = 1', 'from .pkg import (α as gone, 名, kept as name😀)', ...suffix], 'gone', '',
        ['α as', '😀root', '名', 'name\ud83d', 'quer']);
    replay('incomplete dotted namespace alias in a function', [...prefix,
        'def run(param):', '    import pkg.sub as gone, other as alias', '    query', '    later = 2'],
    'gone', '', ['sub as', 'other', 'quer']);

    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name} ${version}: verified ${integrity}`);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
