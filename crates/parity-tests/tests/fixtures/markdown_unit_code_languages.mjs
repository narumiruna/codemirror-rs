// TMPDIR=<scratch> node markdown_unit_code_languages.mjs <offline-archive-root> > markdown_unit_code_languages.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-code-languages-'));
const dateNow = Date.now;
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {ensureSyntaxTree, foldable, getIndentation, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {commonmarkLanguage, markdown} = await load('@codemirror/lang-markdown');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {javascriptLanguage, typescriptLanguage, tsxLanguage} = await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    // These cases test completed trees and callback order, not parse deadlines.
    Date.now = () => 4_000_000;
    const packages = [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    });
    const emit = row => console.log(JSON.stringify(row));
    emit({packages});

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const range = ({from, to}) => [from, to];
    const marker = new NodeProp();
    const mark = (language, top, name) => language.configure({props: [marker.add({[top]: name})]});
    const sheet = mark(cssLanguage, 'StyleSheet', 'sheet');
    const styles = mark(cssLanguage.configure({top: 'Styles'}), 'Styles', 'styles');
    const script = mark(javascriptLanguage, 'Script', 'script');
    const typescript = mark(typescriptLanguage, 'Script', 'ts');
    const tsx = mark(tsxLanguage, 'Script', 'tsx');
    const json = mark(jsonLanguage, 'JsonText', 'json');
    const rules = [['css', sheet], ['decl', styles], ['js', script], ['js', json], ['ts', typescript],
        ['json', json], ['tsx', tsx], ['💡', script], ['\ud800', json], ['js\u0085tail', script], ['', json]];
    const languages = [['C', cssLanguage], ['J', javascriptLanguage], ['N', jsonLanguage], ['H', htmlLanguage]];
    const data = languages.map(([name, language]) => language.data.of({codeProbe: name}));
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    for (const [name, tag] of Object.entries(tags)) {
        if (typeof tag !== 'object') continue;
        for (const modifier of ['constant', 'definition', 'function', 'special', 'standard']) {
            tagNames.set(tags[modifier](tag), `${name}.${modifier}`);
        }
    }
    const complete = state => {
        const tree = ensureSyntaxTree(state, state.doc.length, 1000);
        assert.equal(tree?.length, state.doc.length);
        if (tree !== syntaxTree(state)) state = state.update({}).state;
        assert.equal(tree, syntaxTree(state));
        return state;
    };
    const capture = (lines, config, probes = []) => {
        const selected = config === 'single' ? [['js', script]] : config === 'rules' || config === 'mixed' ? rules : [];
        const calls = [];
        const options = {};
        if (selected.length) options.codeLanguages = word => {
            calls.push(units(word));
            assert(!/\s/u.test(word), `expected only the first word, got ${word}`);
            return selected.find(([key]) => key === word)?.[1] ?? null;
        };
        if (config === 'mixed' || config === 'fallback') options.defaultCodeLanguage = json;
        if (config === 'fallback-css') options.defaultCodeLanguage = sheet;
        if (config === 'fallback-js') options.defaultCodeLanguage = script;
        const extensions = config === 'bare' ? commonmarkLanguage : markdown(options);
        const state = complete(EditorState.create({doc: Text.of(lines), extensions: [extensions, data]}));
        const tree = syntaxTree(state);
        const overlays = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount || !['FencedCode', 'CodeBlock'].includes(node.name)) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(range));
            assert.equal(mount.bracketed, node.name === 'FencedCode');
            const origin = ranges[0][0], nodes = [];
            let depth = 0;
            mount.tree.iterate({
                enter({name, from, to}) { nodes.push([depth++, name, origin + from, origin + to]); },
                leave() { depth--; },
            });
            overlays.push({kind: node.name, host: range(node), ranges, nodes, marker: mount.tree.type.prop(marker)});
        }});
        const regions = languages.map(([, language]) => language.findRegions(state).map(range));
        const jsx = [];
        const active = Array.from({length: state.doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const metadata = state.languageDataAt('codeProbe', at, side);
            const found = languages.filter(([, language]) => language.isActiveAt(state, at, side)).map(([name]) => name);
            assert.deepEqual(metadata, found);
            if (state.languageDataAt('commentTokens', at, side)[0]?.block?.open === '{/*') jsx.push([at, side]);
            return found[0] ?? '-';
        }).join('')).join('');
        const neutralJsx = [];
        const neutral = Array.from({length: state.doc.length + 1}, (_, at) => {
            const metadata = state.languageDataAt('codeProbe', at, 0);
            const found = languages.filter(([, language]) => language.isActiveAt(state, at, 0)).map(([name]) => name);
            assert.deepEqual(metadata, found);
            if (state.languageDataAt('commentTokens', at, 0)[0]?.block?.open === '{/*') neutralJsx.push(at);
            return found[0] ?? '-';
        }).join('');
        const highlights = [];
        if (probes.length) highlightTree(tree, {style: values => values.map(tag => {
            assert(tagNames.has(tag));
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) {
                highlights.at(-1)[1] = to;
            } else highlights.push([from, to, style]);
        });
        const services = probes.map(([line, col, side]) => {
            const {from, to} = state.doc.line(line);
            const at = from + col;
            const fold = foldable(state, from, to);
            const bracket = matchBrackets(state, at, side);
            return {at, line, side, fold: fold ? range(fold) : null, indent: getIndentation(state, at),
                bracket: bracket ? [range(bracket.start), bracket.end ? range(bracket.end) : null, bracket.matched] : null};
        });
        const completion = [];
        for (const prefix of ['color: re', 'const da', 'const n: num', 'x: "', 'const n = {']) {
            const start = state.doc.toString().indexOf(prefix);
            if (start < 0) continue;
            const at = start + prefix.length;
            const results = state.languageDataAt('autocomplete', at, -1).map(source => {
                const result = source(new CompletionContext(state, at, true));
                assert(!result?.then, 'expected a synchronous stock source');
                return result ? {from: result.from, to: result.to ?? null,
                    options: result.options.map(option => [units(option.label), option.type ?? null])} : null;
            });
            completion.push({at, results});
        }
        return {config, calls, overlays, regions, active, highlights, services, completion, jsx, neutral, neutralJsx};
    };
    const examples = [
        ['mixed with HTML and indented fallback', [
            '```css opts', '.a {', '  color: red;', '}', '```', '',
            '<style>.b { color: blue; }</style>', '',
            '> ```js\uFEFFoptions', '> const data = {', '>   x: "😀\ud800",', '>   y: 2', '> };', '> ```', '',
            '<script>const n = 3;</script>', '',
            '    [', '      1,', '      2', '    ]', '',
            '```unknown', 'true', '```', '', '```', 'null', '```', '',
            '```json', '```',
        ], ['mixed', 'fallback', 'default', 'bare'], [
            [2, 3, 1], [2, 4, -1], [3, 2, 1], [10, 15, 1], [10, 16, -1], [11, 4, 1], [18, 4, 1], [18, 5, -1], [19, 6, 1],
        ]],
        ['exact words and structured lines', [
            '- ~~~decl\u00a0opts', '  color: red;\r', '  width: 1px;\nheight: 2px;', '  ~~~', '',
            '```ts\tfoo', 'const n: number = 1;', '```', '',
            '```JS', 'false', '```', '',
            '```💡 options', '1 + 2;', '```', '',
            '```\ud800 opts', 'false', '```', '',
            '```js\u0085tail', '1;', '```', '',
            '```\u00a0not-a-word', 'null', '```', '',
            '```\r\njs\ropts', '1;', '```', '',
            '```j\\s', 'false', '```', '',
            '```', '[]', '```', '', '    []',
        ], ['rules', 'single']],
        ['quote gaps in CSS and indented fallback', [
            '> ```css', '> .a {', '>   color: red;', '> }', '> ```', '',
            '>     {', '>       "x": 1', '>     }',
        ], ['mixed']],
        ['tsx metadata', ['```tsx', 'const el: T = <Widget label="😀" value={1}>text</Widget>;', '```'], ['rules']],
        ['indented fallback CSS', ['    .a {', '      color: red;', '    }'], ['fallback-css']],
        ['indented fallback JS', ['    const n = {', '      value: 1', '    };'], ['fallback-js']],
    ];
    for (const [name, lines, variants, probes] of examples) {
        const observed = variants.map(config => capture(lines, config, config === 'mixed' ? probes : []));
        if (name === 'exact words and structured lines') {
            for (const {calls} of observed) {
                assert.deepEqual(calls, ['decl', 'ts', 'JS', '💡', '\ud800', 'js\u0085tail', '', 'js', 'j\\s'].map(units));
            }
        }
        if (name === 'tsx metadata') assert(observed[0].jsx.length > 0);
        emit({name, lines: lines.map(units), variants: observed});
    }

    // A selected strict parser rejects the mixed document even with a default parser.
    for (const [key, language, body] of [['css', sheet, 'a { [ }'], ['js', script, 'let = ;'], ['json', json, '[,]']]) {
        const lines = ['```' + key, body, '```'];
        const hardened = language.configure({strict: true});
        const install = markdown({codeLanguages: () => hardened, defaultCodeLanguage: json});
        const doc = Text.of(lines);
        let strictError;
        assert.throws(() => install.language.parser.parse(doc.toString()), error => {
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match);
            strictError = Number(match[1]);
            return true;
        });
        assert.throws(() => EditorState.create({doc, extensions: install}), {message: `No parse at ${strictError}`});
        emit({name: `strict ${key}`, lines: lines.map(units), variants: [capture(lines, 'mixed')], strict: key, strictError});
    }

    const calls = [];
    const track = select => word => {
        calls.push(units(word));
        return select(word);
    };
    const select = track(word => word === 'css' ? sheet : word === 'js' ? script : null);
    const decline = track(() => null);
    const slot = new Compartment();
    const install = markdown({codeLanguages: select, defaultCodeLanguage: json});
    const lines = ['```css opts', '.a {}', '```', '', '``` \t', '[]', '```', '', '```css', '```'];
    let state = complete(EditorState.create({doc: Text.of(lines), extensions: slot.of(install)}));
    const markers = tree => {
        const result = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (mount && node.name === 'FencedCode') result.push(mount.tree.type.prop(marker));
        }});
        return result;
    };
    const original = syntaxTree(state), lifecycle = {};
    const read = (name, previous) => {
        const tree = syntaxTree(state);
        lifecycle[name] = {calls: calls.splice(0), same: tree === previous, markers: markers(tree)};
        assert.deepEqual(calls, []);
        return tree;
    };
    const update = (name, spec) => {
        const previous = syntaxTree(state);
        state = complete(state.update(spec).state);
        return read(name, previous);
    };
    read('initial');
    update('selection', {selection: {anchor: 1}});
    update('same', {effects: slot.reconfigure(install)});
    // Change both info strings so neither fenced block can be reused as a fragment.
    const changes = [1, 9].map(line => {
        const start = state.doc.line(line).from;
        return {from: start + 3, to: start + 6, insert: 'js'};
    });
    const edited = update('edit', {changes});
    update('replace', {effects: slot.reconfigure(markdown({codeLanguages: decline, defaultCodeLanguage: json}))});
    update('fallback', {effects: slot.reconfigure(markdown({codeLanguages: decline, defaultCodeLanguage: styles}))});
    assert.deepEqual(calls, []);
    emit({lines: lines.map(units), changes, lifecycle, retained: [markers(original), markers(edited)]});
} finally {
    Date.now = dateNow;
    rmSync(scratch, {recursive: true, force: true});
}
