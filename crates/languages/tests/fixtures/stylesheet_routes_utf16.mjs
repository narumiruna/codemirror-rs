// node stylesheet_routes_utf16.mjs <local npm archives> > stylesheet_routes_utf16.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'stylesheet-routes-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const options = new Map();
const samples = ['', 'x-y', '-', '--', '--_9-', '@Tone', '$Tone', '--\ud800'];
const keys = ['WebkitTransform', 'zIndex', 'color', 'cssFloat', '--\ud800'];
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {css, cssCompletionSource} = await load('@codemirror/lang-css');
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {ensureSyntaxTree, syntaxTree, LanguageDescription, LanguageSupport} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    emit({pins: Array.from(installed.keys()).sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), samples: samples.map(units), keys: keys.map(units)});

    globalThis.document = {body: {style: Object.assign(Object.create({WebkitTransform: ''}),
        Object.fromEntries(keys.slice(1).map(key => [key, ''])))}};
    const supports = {css: css(), less: less(), scss: sass(), sass: sass({indented: true})};
    const sources = [cssCompletionSource, lessCompletionSource, sassCompletionSource];
    const nodeRows = (root, origin) => {
        const rows = [];
        let depth = 0;
        root.cursor().iterate(node => rows.push([depth++, node.type.id, node.name, node.from - origin,
            node.to - origin, node.type.isError]), () => depth--);
        return rows;
    };
    function result(state, pos, source, explicit) {
        const got = source(new CompletionContext(state, pos, explicit));
        if (!got) return null;
        assert.equal(got.to, undefined);
        assert.equal(got.filter, undefined);
        const items = got.options.map(({label, type, apply}) => [units(label), type, apply === undefined ? null : units(apply)]);
        const key = JSON.stringify(items);
        if (!options.has(key)) {
            options.set(key, options.size);
            emit({optionSet: options.size - 1, items});
        }
        return {from: got.from, set: options.get(key), valid: samples.map(s => got.validFor.test(s))};
    }
    function stateWith(source, extensions) {
        const state = EditorState.create({doc: Text.of(source.split('\n')), extensions});
        assert(ensureSyntaxTree(state, state.doc.length, 5000));
        return state;
    }
    function snapshot(state, pos) {
        const data = side => [state.languageDataAt('autocomplete', pos, side).map(source => sources.indexOf(source)),
            state.languageDataAt('wordChars', pos, side), state.languageDataAt('commentTokens', pos, side),
            state.languageDataAt('indentOnInput', pos, side).map(rx => ['\u00a0}', '\r}', '\u0085}', '} ', 'x}'].map(s => rx.test(s)))];
        return {pos, data: [-1, 1].map(data), results: sources.map(source => [false, true].map(explicit => result(state, pos, source, explicit)))};
    }
    function direct(dialect, name, marked, top = 'StyleSheet') {
        const pos = marked.indexOf('|');
        assert(pos >= 0 && pos === marked.lastIndexOf('|'));
        const source = marked.replace('|', '');
        const {language, support} = supports[dialect];
        const state = stateWith(source, [language.configure({top}), support]);
        emit({direct: name, dialect, top, lines: source.split('\n').map(units), ...snapshot(state, pos)});
    }
    direct('less', 'AtKeyword differs by predicate', '/*\ud800\r\udc00*/\n@Tone: red; a { color: @To|ne; }');
    direct('scss', 'SassVariableName differs by predicate', '$Tone: red; a { color: $To|ne; }');
    direct('sass', 'custom property on indented Sass', '$Tone: red\na\n  --Tone: red\n  color: var(--To|ne)');
    direct('scss', 'explicit var argument in configured Styles', '$Tone: red; --Tone: blue; color: var(|);', 'Styles');
    direct('css', 'shared configured property options', 'co|lor: red;', 'Styles');
    direct('less', 'shared value options', 'a { color: re|d; }');
    direct('scss', 'Less predicate also sees a Sass at rule', '$Tone: red; @cust|om x;');

    const fence = {
        less: ['@Tone: red; // 😀\r note', 'a {', '  width: 1\ud800;', '  color: @Tone;', '}'],
        scss: ['$Tone: red; // 😀\r note', 'a\ud800 {', '  color: $Tone;', '}'],
        sass: ['$Tone: red', 'a\ud800', '  // 😀\r note', '  color: $Tone', 'b', '  color: red'],
    };
    for (const [dialect, lines] of Object.entries(fence)) {
        const {language, support} = supports[dialect];
        const configured = language.configure({strict: true});
        const languageSupport = new LanguageSupport(configured, support);
        const description = LanguageDescription.of({name: dialect, support: languageSupport});
        const source = `😀\n\n> \`\`\`${dialect} title\n` + lines.map(line => `> ${line}\n`).join('') + '> ```\n\nparagraph';
        const body = [{from: source.indexOf(`> ${lines[0]}`) + 2}];
        for (const line of lines) {
            const {from} = body.at(-1);
            body.at(-1).to = from + line.length + 1;
            body.push({from: body.at(-1).to + 2});
        }
        body.pop();
        // The last CodeText does not include the break before the closing fence.
        body.at(-1).to--;
        const pos = source.lastIndexOf(dialect === 'less' ? '@Tone' : '$Tone') + 3;
        const state = stateWith(source, markdown({codeLanguages: [description], completeHTMLTags: false}));
        const attached = stateWith(source, [markdown({codeLanguages: [description], completeHTMLTags: false}), support]);
        const root = syntaxTree(state).resolveInner(pos, -1);
        let top = root;
        while (!top.type.isTop) top = top.parent;
        assert.equal(top.name, 'StyleSheet');
        const literal = configured.parser.parse(source, [], body).topNode;
        assert.deepEqual(nodeRows(literal, -body[0].from), nodeRows(top, 0));
        const locations = [pos, body[0].from, body[0].to, body[0].to + 1, body[1].from,
            body.at(-1).to, source.lastIndexOf('paragraph') + 2];
        emit({fence: dialect, lines: source.split('\n').map(units), ranges: body.map(r => [r.from, r.to]),
            nodes: nodeRows(top, 0), bare: locations.map(pos => snapshot(state, pos)),
            attached: locations.map(pos => snapshot(attached, pos))});
    }

    function raw(dialect, name, pieces, valid = true, top = 'StyleSheet') {
        const {language} = supports[dialect];
        let source = '😀\n> ';
        const ranges = pieces.map(piece => {
            const from = source.length;
            source += piece;
            const to = source.length;
            source += '> \udc00';
            return {from, to};
        });
        function parse(strict) {
            try {
                const tree = language.parser.configure({top, strict}).parse(source, [], ranges);
                return {nodes: nodeRows(tree.topNode, 0)};
            } catch (error) {
                const match = /^No parse at (\d+)$/.exec(error.message);
                if (!(error instanceof SyntaxError) || !match) throw error;
                return {offset: Number(match[1])};
            }
        }
        const strict = parse(true), recovering = parse(false);
        assert.equal(!!strict.nodes, valid, name);
        emit({raw: name, dialect, top, units: units(source), ranges: ranges.map(r => [r.from, r.to]), strict, recovering});
    }
    raw('less', 'split specializer, units, and call opener', ['@me', 'dia (width: 1', 'px) { a { width: round', '(', '1px); } }']);
    raw('less', 'strict failure at later selected range', ['@Tone: red;\n', 'a { color: ', '}'], false);
    raw('scss', 'split CSS custom property and interpolation', ['-', '-Tone: red; .fo', 'o { x: v', 'ar(--Tone); y: #{', '$Tone}b#{', '1}c; }']);
    raw('scss', 'configured Styles EOF offset', ['$Tone: red;', ' color: var('], false, 'Styles');
    raw('sass', 'newline seam and nested indentation', ['$Tone: red\n', 'a\n', '  &:hover\n', '    color: $Tone\n', '  width: 1px\n', 'b\n', '  color: red']);
    raw('sass', 'indentation width split from newline and between spaces', ['a', '\n ', ' ', 'color: red\n', '  width: 1px\n', 'b\n', '  color: blue']);
    raw('sass', 'strict failure after dedent and selected EOF', ['a\n', '  color: red\n', 'b\n', '  color: var('], false);
    raw('sass', 'short mixin syntax and indented comment terminator at seams', ['/*😀*/', '\n=', 'mix\n', '  color: red\n', 'a\n', '  +', 'mix']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
