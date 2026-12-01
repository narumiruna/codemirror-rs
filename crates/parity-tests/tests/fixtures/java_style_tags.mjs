// node java_style_tags.mjs <archive-root> > java_style_tags.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-style-tags.'));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Do not let the loader download a missing archive.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {syntaxTree} = await load('@codemirror/language');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {getStyleTags, highlightTree, styleTags, tags} = await load('@lezer/highlight');
    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name} ${version}: verified ${integrity}`);
    }

    const names = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function').map(([name, tag]) => [tag, name]));
    for (const [tag, name] of [
        [tags.standard(tags.typeName), 'typeName.standard'],
        [tags.function(tags.variableName), 'variableName.function'],
        [tags.definition(tags.variableName), 'variableName.definition'],
        [tags.function(tags.propertyName), 'propertyName.function'],
        [tags.special(tags.string), 'string.special'],
    ]) names.set(tag, name);
    const nameOf = tag => { assert(names.has(tag), tag.toString()); return names.get(tag); };
    const overrides = styleTags({
        'Program ClassContent': tags.content,
        'ClassBody/...': tags.emphasis,
        'MethodDeclaration/...': tags.meta,
        'MethodInvocation/*/Identifier': tags.function(tags.propertyName),
        'ArgumentList!': [tags.string, tags.special(tags.string)],
        LineComment: [],
    });

    function rules(tree, byteAt) {
        const result = [];
        tree.iterate({enter(node) {
            const rule = getStyleTags(node);
            if (rule) result.push([node.type.id, byteAt(node.from), byteAt(node.to), rule.tags.map(nameOf), rule.opaque, rule.inherit]);
        }});
        return result;
    }

    function spans(tree, byteAt) {
        const result = [];
        highlightTree(tree, {style: input => input.map(nameOf).join(' ')}, (from, to, style) => {
            const start = byteAt(from), end = byteAt(to), last = result.at(-1);
            if (last && last[1] === start && last[2] === style) last[1] = end;
            else result.push([start, end, style]);
        });
        return result;
    }

    function attached(state, source) {
        return spans(syntaxTree(state), projectedOffsets(source).byteAt);
    }

    for (const {name, top, strict, source, replace, recovered = false} of [
        {name: 'program with mixed line endings', top: 'Program', strict: true,
            source: '// banner 😀\r\npublic class Demo {\r  /* 文 */ int[] n = {1, 2};\n  void f() {\r\n    // local\r    n[0]++;\n    this.run("😀舟", n);\r\n  }\r\n}\n',
            replace: ['😀舟', '新é']},
        {name: 'standalone members with a text block', top: 'ClassContent', strict: true,
            source: '// banner 😀\r\nString text = """\r\n  😀舟\r\n  """;\rchar letter = \'z\';\nvoid f() { if (true) call(text, 3.14); }\r\n',
            replace: ['😀舟', '新é']},
        {name: 'program missing assignment value', top: 'Program', strict: false, recovered: true,
            source: 'class Demo {\r\n  void f() { /* 😀舟 */ this.run(1); int n = ; }\r\n}\n',
            replace: ['= ;', '= 3;']},
        {name: 'standalone members missing assignment value', top: 'ClassContent', strict: false, recovered: true,
            source: '// comment 😀\r\nvoid f() { String value = "舟"; this.run(value); int n = ; }\r\n',
            replace: ['= ;', '= 3;']},
    ]) {
        const stock = javaLanguage.configure({top, strict});
        const configured = stock.configure({props: [overrides]});
        const slot = new Compartment();
        const initial = EditorState.create({doc: source, extensions: [slot.of(stock)]});
        const active = initial.update({effects: slot.reconfigure(configured)}).state;
        const [remove, insert] = replace;
        const from = active.doc.toString().indexOf(remove);
        assert(from >= 0);
        const to = from + remove.length;
        const {byteAt} = projectedOffsets(source);
        const tx = active.update({changes: {from, to, insert}});
        const after = projectInput(source, tx);
        const restored = tx.state.update({effects: slot.reconfigure(stock)}).state;

        const raw = (lang, text, includeSpans = false) => {
            const tree = lang.parser.parse(text);
            let hasError = false;
            tree.iterate({enter(node) { hasError ||= node.type.isError; }});
            assert.equal(hasError, recovered && text === source, name);
            const offset = pos => Buffer.byteLength(text.slice(0, pos));
            return {rules: rules(tree, offset), ...(includeSpans ? {spans: spans(tree, offset)} : {})};
        };
        const editorStock = attached(initial, source);
        const editorConfigured = attached(active, source);
        assert.notDeepEqual(editorStock, editorConfigured);
        console.log(JSON.stringify({name, top, strict, recovered, source, after, edit: [byteAt(from), byteAt(to), insert],
            rawStock: raw(stock, source, true), rawConfigured: raw(configured, source), rawRepaired: raw(configured, after),
            editorStock, editorConfigured, editorEdited: attached(tx.state, after), editorRestored: attached(restored, after)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
