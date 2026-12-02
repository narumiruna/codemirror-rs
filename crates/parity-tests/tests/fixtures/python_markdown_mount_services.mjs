// node crates/parity-tests/tests/fixtures/python_markdown_mount_services.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-markdown.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {markdown} = await load('@codemirror/lang-markdown');
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const {bracketMatching, foldable, forceParsing, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const {NodeProp} = await load('@lezer/common');
    const host = markdown({codeLanguages: name => name === 'python' ? pythonLanguage : null});
    const configs = [{}, {maxScanDistance: 1}, {brackets: '\t\r'}];
    const matching = configs.map(options => bracketMatching(options));
    const plugins = matching.map(extensions => extensions.flat(Infinity)
        .find(value => value instanceof ViewPlugin));
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    const open = (doc, separator) => matching.map(extension => complete(EditorState.create({doc,
        extensions: [host, extension, separator ? EditorState.lineSeparator.of(separator) : []],
    })));
    const offset = (raw, separator) => separator ? at => Buffer.byteLength(raw.slice(0, at))
        : projectedOffsets(raw).byteAt;

    function capture(states, raw, separator) {
        const state = states[0], logical = state.doc.toString(), byte = offset(raw, separator);
        const region = range => [byte(range.from), byte(range.to)];
        const tree = syntaxTree(state);
        const nodes = [];
        tree.iterate({enter(node) {
            if (node.name !== 'FencedCode') return;
            const mount = node.node.tree.prop(NodeProp.mounted);
            assert.equal(mount.tree.type.name, 'Script');
            let depth = 0;
            const origin = node.from + mount.overlay[0].from;
            mount.tree.cursor().iterate(child => {
                nodes.push([child.name, byte(origin + child.from), byte(origin + child.to), depth++]);
            }, () => depth--);
        }});
        assert(nodes.length && nodes.every(([name]) => name !== '⚠'), tree.toString());
        const regions = pythonLanguage.findRegions(state).map(region);
        const paint = [];
        highlightTree(tree, {style: tagged => [[tags.string, 'string'], [tags.lineComment, 'lineComment']]
            .find(([tag]) => tagged.includes(tag))?.[1]},
        (from, to, tag) => paint.push([byte(from), byte(to), tag]));
        const folds = Array.from({length: state.doc.lines}, (_, i) => {
            const line = state.doc.line(i + 1);
            const fold = foldable(state, line.from, line.to);
            return regions.some(([start, end]) => start < byte(line.to) && byte(line.to) <= end)
                ? [...region(line), fold ? region(fold) : null] : null;
        }).filter(Boolean);
        const array = logical.indexOf('["'), fake = logical.indexOf('[decoy');
        const closer = logical.indexOf(']', fake + 1);
        const plain = logical.indexOf('[inside');
        const prose = logical.indexOf('[prose'), outside = logical.indexOf('()', logical.indexOf('outside'));
        const sites = [[0, array, 2], [1, array, 2], [1, closer + 1, 2], [0, fake, 1], [0, plain, 2],
            [0, prose, 1], [0, outside + 2, 2]];
        const tab = logical.indexOf('\t');
        if (tab >= 0) sites.push([2, tab, 2], [2, logical.indexOf('\r', tab) + 1, 2]);
        const brackets = sites.map(([index, pos, count]) => {
            assert(pos > 0);
            const at = states[index].update({selection: {anchor: pos}}).state;
            const marks = [];
            for (const it = plugins[index].create({state: at}).decorations.iter(); it.value; it.next()) {
                marks.push([it.value.spec.class === 'cm-matchingBracket', region(it)]);
            }
            assert.equal(marks.length, count, `brackets at ${JSON.stringify(logical.slice(pos - 5, pos + 10))}`);
            return [index, byte(pos), marks];
        });
        return {nodes, regions, paint, folds, brackets};
    }

    const body = ['def café():', '    items = ["🧪 [decoy",', '             second]',
        '    text = """head [inside', '     tail]"""', '    return items # 終', 'value = café() # 尾'];
    const fence = lines => ['# 前書き 😀', '', '[prose', '',
        ...['```python', ...lines, '```'].map(line => '> ' + line), '', 'outside ()'];
    const stored = body.toSpliced(3, 2, '    text = """head [inside\t\ncontent', '     tail]\r"""');
    stored[1] = '    items = ["🧪 [decoy\rinside",';
    stored[5] += '\r';
    const cases = [
        ['quoted LF', fence(body).join('\n'), null],
        ['quoted default CRLF', fence(body).join('\r\n'), null],
        ['quoted explicit LF with CRLF', fence(body).join('\r\n'), '\n'],
        ['quoted stored CR and LF', fence(stored), '||'],
        ['quoted body at child EOF', fence(body.slice(0, -1)).join('\n'), null],
    ];
    for (const [name, input, separator] of cases) {
        const lines = Array.isArray(input);
        let raw = lines ? input.join('\n') : input;
        let states = open(lines ? Text.of(input) : raw, separator);
        const retained = states, original = raw;
        const before = capture(states, raw, separator);
        const steps = [];
        for (const [needle, insert] of [['second', '新しい名前'], ['前書き', '導入']]) {
            const from = states[0].doc.toString().indexOf(needle), to = from + needle.length;
            assert(from >= 0);
            const byte = offset(raw, separator);
            const change = [byte(from), byte(to), insert];
            const bytes = Buffer.from(raw);
            raw = Buffer.concat([bytes.subarray(0, change[0]), Buffer.from(insert), bytes.subarray(change[1])]).toString();
            states = states.map(state => complete(state.update({changes: {from, to, insert}}).state));
            const after = capture(states, raw, separator);
            assert.deepEqual(after, capture(open(lines ? states[0].doc : raw, separator), raw, separator));
            steps.push({change, after});
        }
        assert.deepEqual(before, capture(retained, original, separator));
        console.log(JSON.stringify({name, input, separator, before, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
