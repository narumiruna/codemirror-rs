// TMPDIR=<scratch> node markdown_unit_go.mjs <offline-archive-root> > markdown_unit_go.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-go.'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
const bounds = ({from, to}) => [from, to];
const emit = row => console.log(JSON.stringify(row));

try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatching, defineLanguageFacet, ensureSyntaxTree, foldable, getIndentation,
        languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {goLanguage: stock} = await load('@codemirror/lang-go');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity, commit} = pins.get(name);
        return {name, version, integrity, commit};
    })});

    const facet = defineLanguageFacet({probe: 'named'});
    const named = stock.configure({props: [languageDataProp.add({SourceFile: facet}),
        styleTags({BlockComment: tags.labelName})]});
    const strict = named.configure({strict: true});
    const stockData = stock.data.of({probe: 'stock'});
    const nodeRows = (tree, origin) => {
        let depth = 0;
        const rows = [];
        tree.iterate({enter({type, from, to}) {
            rows.push([depth++, type.id, type.name, origin + from, origin + to]);
        }, leave() { depth--; }});
        return rows;
    };
    function parseRanges(parser, source, pairs) {
        try {
            return nodeRows(parser.parse(source, [], pairs.map(([from, to]) => ({from, to}))), pairs[0][0]);
        } catch (error) {
            assert(error instanceof SyntaxError);
            return {error: +/^No parse at (\d+)$/.exec(error.message)[1]};
        }
    }
    for (const [name, parts, gap] of [
        ['semicolon lookahead crosses excluded text', ['package p  ', '\nvar x = 1', '\nvar y = 2'], '\ud800;😀}'],
        ['slash lookahead crosses a seam', ['package p /', '/ 😀\nvar x = 1'], 'x\n\r'],
        ['whitespace ends at a closer', ['package p\nimport ("m"\t', ')'], '\udc00;\n'],
        ['comment content ends left of its newline', ['package p\n/* a😀', '\nmore ', '*', '/', '\nvar x = 1'], '>\ud800x'],
        ['comment opener and surrogate pair cross seams', ['package p\n/', '*\ud83d', '\ude00 */\nvar x = 1'], '😀\r\n'],
        ['skipped line break does not insert a semicolon', ['package p', 'var x = 1'], '\n'],
        ['strict error in later range', ['package p\n', 'var x = \ud800'], '\n😀>'],
        ['strict error at selected EOF', ['package p\n', 'var x ='], 'x;\r\n'],
    ]) {
        let source = '😀\ud800#';
        const ranges = parts.map(part => {
            const from = source.length;
            source += part + gap;
            return [from, from + part.length];
        });
        emit({name, raw: {units: units(source), ranges,
            strict: parseRanges(strict.parser, source, ranges),
            permissive: parseRanges(named.parser, source, ranges)}});
    }

    const language = markdown({codeLanguages: word => word === 'go' ? strict : null,
        defaultCodeLanguage: stock}).language;
    const permissive = markdown({codeLanguages: word => word === 'go' ? named : null,
        defaultCodeLanguage: stock}).language;
    // A strict Lezer mount can throw from the outer parser. For the omission
    // oracle, disable only that mount. Leave the second fence selected.
    const omit = markdown({codeLanguages: word => word === 'other' ? stock : null}).language;
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag === 'object')
        .flatMap(([name, tag]) => [[tag, name], [tags.definition(tag), `${name}.definition`]]));
    tagNames.set(tags.function(tags.definition(tags.variableName)), 'variableName.definition.function');
    const editor = (doc, language) => EditorState.create({doc,
        extensions: [language, stockData, bracketMatching(), EditorState.lineSeparator.of('~~')]});
    function complete(state) {
        const tree = ensureSyntaxTree(state, state.doc.length, 1000);
        assert.equal(tree?.length, state.doc.length);
        if (tree !== syntaxTree(state)) state = state.update({}).state;
        assert.equal(tree, syntaxTree(state));
        return state;
    }
    function capture(state) {
        state = complete(state);
        const doc = state.doc, tree = syntaxTree(state), overlays = [], highlights = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(bounds));
            overlays.push({kind: node.name, host: bounds(node), ranges,
                nodes: nodeRows(mount.tree, ranges[0][0]), named: mount.tree.type.prop(languageDataProp) === facet});
        }});
        highlightTree(tree, {style: values => values.map(tag => {
            assert(tagNames.has(tag));
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) highlights.at(-1)[1] = to;
            else highlights.push([from, to, style]);
        });
        const active = Array.from({length: doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const [probe] = state.languageDataAt('probe', at, side);
            assert.equal(stock.isActiveAt(state, at, side), probe === 'stock');
            const [comment] = state.languageDataAt('commentTokens', at, side);
            assert.equal(comment?.line, probe === 'stock' ? '//' : undefined);
            assert.deepEqual(state.languageDataAt('autocomplete', at, side), []);
            return ({named: 'N', stock: 'S'})[probe] ?? '-';
        }).join('')).join('');
        const folds = Array.from({length: doc.lines}, (_, i) => {
            const {from, to} = doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? bounds(fold) : null;
        });
        const probes = [];
        const source = doc.toString();
        for (const needle of ['func main() {', 'func other() {']) {
            const from = source.indexOf(needle);
            if (from < 0) continue;
            const at = from + needle.length - 1;
            if (!overlays.some(({ranges}) => ranges.some(([from, to]) => from <= at && at < to))) continue;
            const hit = matchBrackets(state, at, 1);
            assert(hit?.matched);
            const indentAt = doc.lineAt(at + 2).from;
            probes.push({at, bracket: [bounds(hit.start), bounds(hit.end), hit.matched],
                indentAt, indent: getIndentation(state, indentAt)});
        }
        return {lines: doc.toJSON().map(units), overlays, highlights, active, folds, probes,
            regions: stock.findRegions(state).map(bounds)};
    }

    const doc = Text.of([
        'Intro 😀\ud800', '', '> ```go\uFEFFopts', '> package main  ', '> func main() {',
        '>   name := `😀\r', '> 😀tail}`  // inline', '>   /* 😀\ud800', '>   \udc00end */',
        '>   return // trailing', '> }', '> ```', '', '- ```other', '  package other',
        '  func other() {', '    v := `😀', '  continued`', '    _ = v', '  }', '  ```',
    ]);
    let state = complete(editor(doc, language));
    const before = capture(state);
    assert.equal(before.overlays.length, 2);
    assert(before.overlays[0].ranges.length > 4 && before.overlays[1].ranges.length > 3);
    emit({name: 'initial', ...before});
    const edit = (from, to, insert) => {
        state = complete(state.update({changes: {from, to, insert: Text.of(insert.split('\n'))}}).state);
        return [from, to, units(insert)];
    };
    const shift = edit(0, 0, 'Lead 😀\n\n');
    emit({name: 'shifted', edit: shift, ...capture(state)});
    const rawAt = state.doc.toString().indexOf('😀tail') + 1;
    const changed = edit(rawAt, rawAt + 1, '\ude01😀');
    emit({name: 'edited across the quoted raw string', edit: changed, ...capture(state)});
    const at = state.doc.toString().indexOf('return //');
    const broken = state.doc.replace(at, at, Text.of(['\ud800 ']));
    assert.throws(() => language.parser.parse(broken.toString()), {
        name: 'SyntaxError', message: `No parse at ${at}`,
    });
    const omitted = capture(editor(broken, omit));
    assert.equal(omitted.overlays.length, 1);
    emit({name: 'strict omission', edit: [at, at, units('\ud800 ')], ...omitted});
    emit({name: 'permissive recovery', ...capture(editor(broken, permissive))});
    emit({name: 'strict repair', edit: [at, at + 2, []], ...capture(state)});
    emit({name: 'indented default', ...capture(editor(Text.of(['    package plain']), language))});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
