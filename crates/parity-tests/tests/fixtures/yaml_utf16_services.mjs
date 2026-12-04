// node yaml_utf16_services.mjs <local-archive-root> > yaml_utf16_services.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-utf16-services-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    assert.equal(pins.get('@codemirror/language').version, '6.13.1');
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {IndentContext, foldNodeProp, foldable, forceParsing, getIndentation, indentNodeProp,
        indentUnit, language, syntaxTree} = await load('@codemirror/language');
    const yaml = yamlLanguage.configure({bufferLength: 0});
    const configured = yaml.configure({props: [
        foldNodeProp.add({FlowSequence(_node, state) {
            const source = state.doc.toString();
            return {from: source.indexOf('😀') + 1, to: source.indexOf('🦀') + 1};
        }}),
        indentNodeProp.add({
            FlowSequence: cx => cx.baseIndent + 9,
            QuotedLiteral: cx => {
                const parent = cx.continue();
                return parent === null ? null : parent + 7;
            },
        }),
    ]});
    const removed = configured.configure({props: [
        foldNodeProp.add(type => type.name === 'FlowSequence' ? null : undefined),
        indentNodeProp.add(type => ['FlowSequence', 'QuotedLiteral'].includes(type.name) ? null : undefined),
    ]});
    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }

    let stored;
    for (const [name, lines, lifecycle] of [
        ['exact configured ranges and active-language changes', ['["😀",', '  "🦀\ud800\u0020\udc00"', ']'], true],
        ['block pair, item and literal', ['outer:', '  - name: |', '      first 😀', '      \ud800 tail', '  - name: next']],
        ['standalone literal', ['|', '  first 😀', '  tail \ud800', '']],
        ['quoted scalar with content CRLF', ['a: "😀\r\n  \ud800', '  continued \udc00"', 'b: next']],
        ['stored LF', ['value: |', '  first \ud800', '  🦀', 'next: y']],
        ['content LF with the same flattened units', ['value: |\n  first \ud800', '  🦀', 'next: y']],
        ['aligned sequence with a tab before the opener', ['root:\t[ 😀,', '  \ud800,', ' ]']],
        ['incomplete aligned sequence', ['[  😀,', '  \ud800,', '  ']],
        ['incomplete mapping with a closer inside a scalar', ['root: { key: "😀', '    } text\udc00",', '  other: tail', '']],
        ['wrong closer', ['[', '  😀,', '  }']],
        ['leading comments before a mapping', ['# 😀\ud800', '  # comment', 'outer:', '  - first', '  - next']],
        ['base indent across a multiline key', ['{"long 😀', '    key": [', '  \ud800', ']}']],
        ['base indent skips a preceding sibling', ['top: ["long 😀', '    value", [', '  \ud800', ']]']],
        ['empty', ['']],
    ]) {
        const doc = Text.of(lines), source = doc.toString(), slot = new Compartment();
        const stock = complete(EditorState.create({doc, extensions: [slot.of(yaml), indentUnit.of('   '),
            EditorState.tabSize.of(8), EditorState.lineSeparator.of('::')]}));
        const folds = lines.map((_, i) => {
            const {from, to} = doc.line(i + 1);
            return [from, to];
        });
        const splits = new Set([0, doc.length, ...folds.map(([from]) => from)]);
        for (const marker of ['😀', '[', '{', '\r\n']) {
            const at = source.indexOf(marker);
            if (at >= 0) splits.add(at + 1);
        }
        const options = [...splits].flatMap(at => [
            [at, at, false, false], [at, at, true, false], [at, at, true, true],
        ]);
        options.push(...folds.map(([at]) => [at, null, false, true]));
        if (lifecycle) folds.push([0, source.indexOf('😀') + 1]);
        const capture = state => ({
            folds: folds.map(([from, to]) => {
                const span = foldable(state, from, to);
                return span && [span.from, span.to];
            }),
            columns: Array.from({length: doc.length + 1}, (_, at) => getIndentation(state, at)),
            options: options.map(([at, simulateBreak, simulateDoubleBreak, override]) =>
                getIndentation(new IndentContext(state, {simulateBreak, simulateDoubleBreak,
                    overrideIndentation: override ? from => from === 0 ? 11 : 5 : undefined}), at)),
        });
        const result = {name, lines: lines.map(units), folds, options, stock: capture(stock)};
        if (name === 'stored LF') stored = stock;
        if (name === 'content LF with the same flattened units') {
            const from = stored.doc.line(1).to;
            const edited = complete(stored.update({changes: {from, to: from + 1, insert: Text.of(['\n'])}}).state);
            assert(edited.doc.eq(doc));
            assert.equal(edited.doc.toString(), stored.doc.toString());
            assert.deepEqual(capture(edited), result.stock);
        }
        if (lifecycle) {
            const update = (state, extensions) => complete(state.update({effects: slot.reconfigure(extensions)}).state);
            const custom = update(stock, [configured, yaml]);
            const unset = update(custom, [removed, yaml]);
            const other = update(unset, [jsonLanguage, configured, yaml]);
            const detached = update(other, []);
            Object.assign(result, {configured: capture(custom), removed: capture(unset),
                other: capture(other), detached: capture(detached)});
            assert.deepEqual(capture(stock), result.stock);
            assert.deepEqual(capture(custom), result.configured);
        }
        console.log(JSON.stringify(result));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
