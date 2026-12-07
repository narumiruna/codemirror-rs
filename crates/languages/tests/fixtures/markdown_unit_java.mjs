// TMPDIR=<scratch> node markdown_unit_java.mjs <offline-archive-root> > markdown_unit_java.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-java.'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
const bounds = ({from, to}) => [from, to];
const emit = row => console.log(JSON.stringify(row));

try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, ensureSyntaxTree, foldable, getIndentation, languageDataProp,
        matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {javaLanguage: stock} = await load('@codemirror/lang-java');
    const {parser: raw} = await load('@lezer/java');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity, commit} = pins.get(name);
        return {name, version, integrity, commit};
    })});

    const nodeRows = (tree, origin) => {
        const rows = [];
        let depth = 0;
        tree.iterate({enter({type, from, to}) {
            rows.push([depth++, type.id, type.name, origin + from, origin + to]);
        }, leave() { depth--; }});
        return rows;
    };
    function parseRanges(parser, source, ranges) {
        try {
            return nodeRows(parser.parse(source, [], ranges.map(([from, to]) => ({from, to}))), ranges[0][0]);
        } catch (error) {
            assert(error instanceof SyntaxError);
            return {error: +/^No parse at (\d+)$/.exec(error.message)[1]};
        }
    }
    for (const [top, name, parts, gap] of [
        ['Program', 'keywords, comments, CR and surrogate seams',
            ['cl', 'ass C { /', '*😀\r*', '/ String s = "\ud83d', '\ude00"; }'], '>\n\ud800☃'],
        ['ClassContent', 'line comment runs through a gap without a newline',
            ['// 😀\r', 'still comment', '\nStr', 'ing s = "😁";'], '\n!!!'],
        ['Program', 'strict failure in a later range', ['class C {\n', 'String s = "😀"; @', ' # }'], '😀>\r\n'],
        ['ClassContent', 'unpaired surrogate after a quoted token', ['String s = "😀";', '\udc00 int i;'], '>\ud800\n'],
        ['ClassContent', 'strict failure at selected EOF', ['int x; // 😀\r', '\nvoid f() {'], '}\n😀'],
    ]) {
        let source = '😀\ud800#';
        const ranges = parts.map(part => {
            const from = source.length;
            source += part + gap;
            return [from, from + part.length];
        });
        emit({name, top, raw: {units: units(source), ranges,
            strict: parseRanges(raw.configure({top, strict: true}), source, ranges),
            permissive: parseRanges(raw.configure({top}), source, ranges)}});
    }

    const facet = defineLanguageFacet({probe: 'named'});
    const named = stock.configure({props: [languageDataProp.add({Program: facet}),
        styleTags({BlockComment: tags.labelName})]});
    const strict = named.configure({strict: true});
    const members = stock.configure({top: 'ClassContent'});
    const data = stock.data.of({probe: 'members'});
    const install = parser => markdown({codeLanguages: word =>
        word === 'java' || word === '\ud800' ? parser : null, defaultCodeLanguage: members});
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag === 'object')
        .flatMap(([name, tag]) => [[tag, name], ...['definition', 'function', 'standard']
            .map(modifier => [tags[modifier](tag), `${name}.${modifier}`])]));
    function complete(state) {
        const tree = ensureSyntaxTree(state, state.doc.length, 1000);
        assert.equal(tree?.length, state.doc.length);
        if (tree !== syntaxTree(state)) state = state.update({}).state;
        assert.equal(tree, syntaxTree(state));
        return state;
    }
    const editor = (doc, language) => complete(EditorState.create({doc,
        extensions: [language, data, EditorState.lineSeparator.of('~~')]}));
    function capture(state) {
        const doc = state.doc, source = doc.sliceString(0), tree = syntaxTree(state);
        const overlays = [], highlights = [];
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
            assert.equal(stock.isActiveAt(state, at, side), probe === 'members');
            assert.equal(state.languageDataAt('commentTokens', at, side)[0]?.line, probe === 'members' ? '//' : undefined);
            return ({named: 'N', members: 'M'})[probe] ?? '-';
        }).join('')).join('');
        const folds = Array.from({length: doc.lines}, (_, i) => {
            const {from, to} = doc.line(i + 1), fold = foldable(state, from, to);
            return fold ? bounds(fold) : null;
        });
        const probes = [];
        for (const needle of ['class C {', 'void f() {', 'void g() {']) {
            const from = source.indexOf(needle), at = from + needle.length - 1;
            if (from < 0 || !overlays.some(({ranges}) => ranges.some(([start, end]) => start <= at && at < end))) continue;
            const hit = matchBrackets(state, at, 1);
            assert(hit?.matched && hit.end);
            const indentAt = doc.line(doc.lineAt(at).number + 1).from;
            probes.push({at, bracket: [bounds(hit.start), bounds(hit.end), hit.matched],
                indentAt, indent: getIndentation(state, indentAt)});
        }
        return {lines: doc.toJSON().map(units), overlays, active, highlights, folds, probes,
            regions: stock.findRegions(state).map(bounds)};
    }

    const doc = Text.of([
        'Intro 😀\ud800', '', '> ```\ud800\uFEFFopts', '> class C {', '>   void f() {',
        '>     /* 😀\r', '>        😁end */', '>     String s = "😀";',
        '>     String t = """', '> line\rcontent 😀', '>       """;',
        '>     f(); // 😀\r still a comment', '>     A<B> x; x = a < b ? c : d;', '>   }', '> }', '> ```', '',
        '- ```other', '  void g() {', '    int[] xs = {1, 2};', '  }', '  ```', '',
        '# Tail', '', '    int tail;', '', '```java', '```',
    ]);
    const host = install(strict);
    const initial = editor(doc, host);
    const before = capture(initial);
    assert.equal(before.overlays.length, 3);
    assert(before.overlays[0].ranges.length > 4 && before.overlays[1].ranges.length === 3);
    emit({name: 'initial', ...before});
    const at = doc.sliceString(0).indexOf('"😀"') + 2;
    const insert = '\ude01😀';
    const edited = complete(initial.update({changes: {from: at, to: at + 1, insert}}).state);
    emit({name: 'edit inside surrogate pair', edit: [at, at + 1, units(insert)], ...capture(edited)});
    const invalidAt = edited.doc.sliceString(0).indexOf('f();');
    const broken = edited.doc.replace(invalidAt, invalidAt, Text.of(['\ud800 ']));
    assert.throws(() => host.language.parser.parse(broken.sliceString(0)), {
        name: 'SyntaxError', message: `No parse at ${invalidAt}`,
    });
    assert.throws(() => complete(edited.update({changes: {from: invalidAt, insert: '\ud800 '}}).state), {
        name: 'SyntaxError', message: `No parse at ${invalidAt}`,
    });
    // The strict state remains unchanged. Parse the same edit with recovery.
    const recovered = capture(editor(broken, install(named)));
    assert.equal(recovered.overlays.length, 3);
    emit({name: 'strict failure', edit: [invalidAt, invalidAt, units('\ud800 ')], lines: recovered.lines});
    emit({name: 'permissive recovery', ...recovered});
    assert.deepEqual(capture(initial), before);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
