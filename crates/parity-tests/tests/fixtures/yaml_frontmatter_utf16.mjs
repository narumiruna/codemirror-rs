// node crates/parity-tests/tests/fixtures/yaml_frontmatter_utf16.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-yaml-frontmatter-'));
const units = s => Array.from({length:s.length}, (_, i) => s.charCodeAt(i));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {goLanguage} = await load('@codemirror/lang-go');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {DocInput, foldable, getIndentation, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {getStyleTags, tags} = await load('@lezer/highlight');
    const languages = {json: jsonLanguage, xml: xmlLanguage, yaml: yamlLanguage, go: goLanguage,
        java: javaLanguage, 'java-members': javaLanguage.configure({top: 'ClassContent'}),
        lezer: lezerLanguage, rust: rustLanguage, 'rust-strict-empty': rustLanguage.configure({strict: true}),
        wast: wastLanguage};
    const parsers = {...languages, json: json(),
        'json-strict': jsonLanguage.configure({strict:true}),
        'lezer-strict': lezerLanguage.configure({strict:true}),
        'rust-strict': rustLanguage.configure({strict:true})};
    const rows = tree => {
        let depth = 0;
        const result = [];
        tree.iterate({mode:IterMode.IgnoreMounts,
            enter(n) { result.push([depth++, n.type.id, n.name, n.from, n.to]); },
            leave() { depth--; },
        });
        return result;
    };
    for (const [name, source, body = 'json', separator = null] of [
        ['empty', ['']],
        ['body only', ['["😀\ud800"]']],
        ['yaml and configured json', ['---', 'name: "😀\udc00"', '---', '{"a": 1}']],
        ['yaml and parser-only xml', ['---', 'name: 舟', '---', '<😀>\ud800</😀>'], 'xml'],
        ['yaml body', ['---', 'a: b', '---', 'c: d'], 'yaml'],
        ['JSON body with a surrogate pair', ['---', 'a: b', '---', '["😀"]']],
        ['adjacent delimiters', ['---', '---', '{}']],
        ['empty header with blank line', ['---', '', '---', '{}']],
        ['closing separator at EOF', ['---', 'name: a', '---']],
        ['closing line then empty body line', ['---', 'name: a', '---', '']],
        ['missing closing separator', ['---', 'name: a', '{}']],
        ['opening delimiter with spaces', ['--- ', 'a: b', '---', '{}']],
        ['closing delimiter with tabs', ['---', 'a: b', '---\t', '{}']],
        ['not at the start', [' ', '---', 'a: b', '---', '{}']],
        ['raw LF stored as content', ['---\na: b\n---\n{}'], 'json', '||'],
        ['raw CRLF stored as content', ['---\r\na: b\r\n---\r\n{}'], 'json', '||'],
        ['lone CR stored as content', ['---\ra: b\r---\r{}'], 'json', '||'],
        ['default CRLF separators', '---\r\nname: 😀\r\n---\r\n["\ud800"]'],
        ['explicit LF and raw CRLF', '---\r\nname: 😀\r\n---\r\n["\ud800"]', 'json', '\n'],
        ['multi-unit stored separator', '---\u0000\ud800name: 舟\u0000\ud800---\u0000\ud800{}', 'json', '\u0000\ud800'],
        ['strict body failure counts the outer prefix', ['---', 'name: 舟', '---', '{"a":]'], 'json-strict'],
        ['Lezer mounted directives, comments and literal pairs', ['---', 'name: 😀\ud800', '---', '@top Document { Word* }', '@tokens { Word { $[A-Z]+ } }', '// 😀\ud800'], 'lezer'],
        ['Lezer mounted recovery at a cut surrogate', ['---', 'name: 舟', '---', 'Rule { "\ud800" |', '  Other'], 'lezer'],
        ['Lezer mounted strict error counts the outer prefix', ['---', 'name: 舟', '---', 'Rule { "a" |'], 'lezer-strict'],
        ['Go mounted generics and implicit semicolons', ['---', 'name: 😀', '---', 'package p', 'func f[T any](v T) T {', '  return v // \ud800', '}'], 'go'],
        ['Go mounted one-line recovery with a stored CR', ['---', 'name: \udc00', '---', 'package p', 'func a() {\rreturn }', 'func b() {}'], 'go', '\n'],
        ['Java mounted program with a body string', ['---', 'name: 😀', '---', 'class C<T> {', '  String s = "😀\ud800";', '}'], 'java'],
        ['Java mounted member root', ['---', 'name: 😀\ud800', '---', 'int value;', 'String s = "\udc00";'], 'java-members'],
        ['Rust mounted raw string and exact content breaks', ['---', 'name: 😀\udc00', '---', 'fn f() {', '  let a = r#"😀\ud800\r\nvalue"#;', '}'], 'rust', '||'],
        ['Rust mount strict error is document relative', ['---', 'name: 😀', '---', 'fn f() { let v = (1 + ); }'], 'rust-strict'],
        ['outer recovery leaves only an empty Rust mount in strict mode', ['---', 'name: 😀', '---', 'fn x(\ud800'], 'rust-strict-empty'],
        ['WAST mounted applications and exact names', ['---', 'name: 舟\ud800', '---', '(module', '  (func $f (result i32) (i32.const 0))', '  (data (i32.const 0) "😀\udc00"))'], 'wast'],
        ['WAST mounted empty raw body', ['---', 'name: 😀', '---', ''], 'wast'],
    ]) {
        const state = EditorState.create({doc:Array.isArray(source) ? Text.of(source) : source,
            extensions:separator === null ? [] : EditorState.lineSeparator.of(separator)});
        const wrapper = yamlFrontmatter({content:parsers[body]});
        const parse = () => wrapper.language.parser.parse(new DocInput(state.doc));
        if (body.endsWith('-strict')) {
            let offset;
            assert.throws(parse, error => {
                offset = Number(/^No parse at (\d+)$/.exec(error.message)?.[1]);
                return error instanceof SyntaxError && Number.isInteger(offset);
            });
            console.log(JSON.stringify({name, lines:state.doc.toJSON().map(units), body, offset}));
            continue;
        }
        const tree = parse();
        const mounts = [], dash = [];
        tree.iterate({mode:IterMode.IgnoreMounts, enter(n) {
            if (getStyleTags(n)?.tags.includes(tags.meta)) dash.push([n.from,n.to]);
            const mount = n.tree?.prop(NodeProp.mounted);
            if (mount) {
                assert.equal(mount.overlay, null);
                const parser = n.name === 'FrontmatterContent' ? yamlLanguage.parser :
                    languages[body].parser;
                assert.deepEqual(rows(mount.tree), rows(parser.parse(new DocInput(state.doc), [], [{from:n.from, to:n.to}])));
                mounts.push([n.name, n.from, n.to, rows(mount.tree)]);
            }
        }});
        const bodyLanguage = languages[body];
        const extra = !['json', 'xml', 'yaml'].includes(body);
        const dataExtensions = extra ? [yamlLanguage.data.of({mountProbe: 'header'}),
            bodyLanguage.data.of({mountProbe: 'body'})] : [];
        const active = EditorState.create({doc:state.doc, extensions:[wrapper, dataExtensions]});
        const probe = Array.from({length:state.doc.length + 1}, (_, pos) => [-1, 1].map(side => {
            let top = syntaxTree(active).topNode;
            for (let node = top; node; node = node.enter(pos, side, IterMode.ExcludeBuffers | IterMode.EnterBracketed)) {
                if (node.type.isTop) top = node;
            }
            const mount = top.name === 'Document' && top.tree === syntaxTree(active)
                ? null : [top.from, top.to];
            return [mount, yamlLanguage.isActiveAt(active, pos, side), bodyLanguage.isActiveAt(active, pos, side)];
        }));
        const regions = [yamlLanguage, jsonLanguage, xmlLanguage].map(language =>
            language.findRegions(active).map(({from,to}) => [from,to]));
        const shift = ' é😀';
        const edited = extra ? active.update({changes: {from: active.doc.line(2).to, insert: shift}}).state : null;
        let editedBody;
        if (edited) syntaxTree(edited).iterate({mode: IterMode.IgnoreMounts, enter(node) {
            if (node.name === 'Body') {
                const mount = node.tree?.prop(NodeProp.mounted);
                assert(mount, name);
                editedBody = [node.from, node.to, rows(mount.tree)];
            }
        }});
        const runtime = extra ? {
            shift: units(shift), editedBody: editedBody ?? null,
            regions: bodyLanguage.findRegions(active).map(({from, to}) => [from, to]),
            data: probe.map((_, pos) => [-1, 1, 0].map(side => active.languageDataAt('mountProbe', pos, side))),
            indents: probe.map((_, pos) => getIndentation(active, pos)),
            brackets: probe.map((_, pos) => [4, 10000].map(maxScanDistance => [-1, 1].map(side => {
                const result = matchBrackets(active, pos, side, {maxScanDistance});
                return result ? [[result.start.from, result.start.to],
                    result.end ? [result.end.from, result.end.to] : null, result.matched] : null;
            }))),
            folds: Array.from({length:active.doc.lines}, (_, i) => {
                const {from, to} = active.doc.line(i + 1);
                const fold = foldable(active, from, to);
                return fold ? [fold.from, fold.to] : null;
            }),
        } : undefined;
        console.log(JSON.stringify({name, lines:state.doc.toJSON().map(units), body, outer:rows(tree), mounts, dash, probe, regions, runtime}));
    }
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
