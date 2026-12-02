// node crates/parity-tests/tests/fixtures/python_frontmatter_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-frontmatter.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch);
    const {python, pythonLanguage} = await load('@codemirror/lang-python');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {bracketMatching, forceParsing, foldable, getIndentation, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name} ${version}: verified ${integrity}`);
    }
    const configs = [
        {}, {maxScanDistance: 1}, {brackets: '\t\r'},
    ];
    const matching = configs.map(options => bracketMatching(options));
    const plugins = matching.map(extensions => extensions.flat(Infinity)
        .find(value => value instanceof ViewPlugin));
    const host = yamlFrontmatter({content: python()});
    const open = (doc, stored, index) => EditorState.create({doc, extensions: [
        host, indentUnit.of('    '), EditorState.tabSize.of(4), matching[index],
        stored ? EditorState.lineSeparator.of('||') : [],
    ]});
    function capture(states, source, stored) {
        const [state] = states;
        const logical = state.doc.toString();
        const byte = stored ? at => Buffer.byteLength(logical.slice(0, at)) : projectedOffsets(source).byteAt;
        const region = range => [byte(range.from), byte(range.to)];
        const tree = syntaxTree(state);
        const script = tree.topNode.getChild('Script');
        assert(script);
        assert.deepEqual(pythonLanguage.findRegions(state), [{from: script.from, to: script.to}]);
        assert.equal(script.to, state.doc.length);
        const nodes = [];
        let depth = 0;
        script.cursor().iterate(node => {
            assert(!node.type.isError);
            nodes.push([node.name, ...region(node), depth++]);
        }, () => depth--);
        const lines = Array.from({length: state.doc.lines}, (_, i) => {
            const line = state.doc.line(i + 1);
            const fold = foldable(state, line.from, line.to);
            return [...region(line), getIndentation(state, line.from), fold && region(fold)];
        });
        const array = logical.indexOf('[', script.from);
        const decoy = logical.indexOf('[', array + 1);
        const closer = logical.indexOf(']', decoy + 1);
        const title = logical.indexOf('(');
        const sites = [[0, title, true], [0, array, true], [1, array, true],
            [1, closer + 1, true], [0, decoy, false]];
        if (stored) {
            // The CR here is inside the short string. The CR before the stored
            // LF after the triple-quoted string is a different syntax type.
            const tab = logical.indexOf('\t', array);
            sites.push([2, tab, true], [2, logical.indexOf('\r', tab) + 1, true]);
        }
        const brackets = sites.map(([index, pos, matched]) => {
            assert(pos > 0);
            const at = states[index].update({selection: {anchor: pos}}).state;
            const marks = [];
            for (const it = plugins[index].create({state: at}).decorations.iter(); it.value; it.next()) {
                assert.equal(it.value.spec.class === 'cm-matchingBracket', matched);
                marks.push(region(it));
            }
            assert.equal(marks.length, matched ? 2 : 1);
            return [index, byte(pos), matched, marks];
        });
        return {body: region(script), nodes, lines, brackets};
    }
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }
    const lines = ['---', 'title: "🧭 (guide)"', '---', 'def café():',
        '\titems = ["🧪 [left\t \rright",', '\t          second]',
        '\ttext = """head\r\ninside', '\t   tail"""\r', '\treturn items', 'tail = café()', ''];
    const clean = lines.map(line => line.replace(/\r\n|\r/g, ' '));
    for (const [name, input] of [
        ['LF control', clean.join('\n')], ['CRLF control', clean.join('\r\n')], ['stored CR and LF content', lines],
    ]) {
        const stored = Array.isArray(input);
        let source = stored ? input.join('\n') : input;
        let states = configs.map((_, index) => complete(open(stored ? Text.of(input) : input, stored, index)));
        assert.equal(states[0].doc.lines, lines.length);
        const first = states;
        const before = capture(states, source, stored);
        const steps = [];
        const original = source;
        for (const [needle, insert] of [['right', '右right'], ['guide', '日本語 guide']]) {
            const logical = states[0].doc.toString();
            const from = logical.indexOf(needle), to = from + needle.length;
            assert(from >= 0);
            const byte = stored ? at => Buffer.byteLength(logical.slice(0, at)) : projectedOffsets(source).byteAt;
            const change = [byte(from), byte(to), insert];
            const bytes = Buffer.from(source);
            source = Buffer.concat([bytes.subarray(0, change[0]), Buffer.from(insert), bytes.subarray(change[1])]).toString();
            states = states.map(state => complete(state.update({changes: {from, to, insert}}).state));
            const after = capture(states, source, stored);
            assert.deepEqual(after, capture(configs.map((_, index) => complete(open(
                stored ? states[0].doc : source, stored, index))), source, stored));
            steps.push({change, after});
        }
        assert.deepEqual(before, capture(first, original, stored));
        console.log(JSON.stringify({name, input, before, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
