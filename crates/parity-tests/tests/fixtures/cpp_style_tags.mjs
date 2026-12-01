// node cpp_style_tags.mjs <archive-root> > cpp_style_tags.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-cpp-styles.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        assert(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`)), name);
    }
    const {parser} = await load('@lezer/cpp');
    const {cppLanguage: stock} = await load('@codemirror/lang-cpp');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {getStyleTags, highlightTree, styleTags, tags: t} = await load('@lezer/highlight');
    const names = new Map(Object.entries(t).filter(([, tag]) => typeof tag !== 'function').map(([name, tag]) => [tag, name]));
    for (const [tag, name] of [
        [t.standard(t.typeName), 'typeName.standard'], [t.special(t.name), 'name.special'],
        [t.special(t.string), 'string.special'], [t.function(t.propertyName), 'propertyName.function'],
        [t.function(t.variableName), 'variableName.function'], [t.definition(t.variableName), 'variableName.definition'],
        [t.function(t.definition(t.variableName)), 'variableName.definition.function'],
    ]) names.set(tag, name);
    const name = tag => { assert(names.has(tag), tag.toString()); return names.get(tag); };
    const rules = (tree, byteAt) => {
        const selected = [];
        tree.iterate({enter(node) {
            const rule = getStyleTags(node);
            if (rule) selected.push([node.type.id, node.name, byteAt(node.from), byteAt(node.to),
                rule.tags.map(name), rule.opaque, rule.inherit]);
        }});
        return selected;
    };
    for (const absent of ['AssignOp', '.', '->', ';']) {
        assert(!parser.nodeSet.types.some(row => row.name === absent), absent);
    }
    const configured = stock.configure({props: [
        styleTags({
            'CompoundStatement/...': t.meta,
            'FunctionDeclarator/Identifier': t.tagName,
            'CallExpression/Identifier': t.namespace,
            FieldIdentifier: t.attributeName,
            'String!': t.keyword,
            LineComment: [],
        }),
        styleTags({'FunctionDeclarator/Identifier': [t.definition(t.variableName), t.keyword]}),
    ]});
    const paint = (state, text, clip = [0, Buffer.byteLength(text)]) => {
        const {byteAt} = projectedOffsets(text);
        const colors = [];
        highlightTree(syntaxTree(state), {style: tags => tags.map(name).join(' ')}, (from, to, color) => {
            const start = Math.max(byteAt(from), clip[0]), end = Math.min(byteAt(to), clip[1]), last = colors.at(-1);
            if (start >= end) return;
            if (last && last[1] === start && last[2] === color) last[1] = end;
            else colors.push([start, end, color]);
        });
        return colors;
    };
    const complete = '#include <vector>\r\n#define INCR(v) ((v) + 1)\r\nexport module lib:impl;\r\n' +
        'namespace util { int g(); }\r\nstruct S { ~S(); int value; int m(); };\r\nint f(S* p, S q) {\r\n' +
        '  // 🦀\r\n  const char* s = "字\\n";\r\n  const char* raw = R"(😀\r\n舟)";\r\n' +
        '  auto y = 1_km;\r\n  p->m(); q.m(); util::g(); g();\r\n  p->value = -1;\r\n' +
        '  return sizeof(s) + (true && false) + (p != nullptr);\r\n}\r\n';
    const broken = 'int f(int x) {\r\n  // 🧪\r  x += ;\r\n  return x;\r\n}\r\n';
    for (const [label, source, old, insert, startAt, endAt] of [
        ['complete', complete, '字', '橋橋', '🦀', '舟'],
        ['ordered recovery', broken, '', '1', '🧪', 'return'],
    ]) {
        const slot = new Compartment();
        const state = EditorState.create({doc: source, extensions: slot.of(configured)});
        const text = state.doc.toString();
        const from = old ? text.indexOf(old) : text.indexOf('+= ;') + 3;
        assert(from >= 0);
        const selected = state.update({selection: {anchor: from}}).state;
        assert.equal(syntaxTree(selected), syntaxTree(state));
        assert.equal(syntaxTree(state).toString().includes('⚠'), !old);
        const tx = selected.update({changes: {from, to: from + old.length, insert}});
        assert(!syntaxTree(tx.state).toString().includes('⚠'));
        const after = projectInput(source, tx);
        const reset = tx.state.update({effects: slot.reconfigure(stock)}).state;
        const restored = reset.update({effects: slot.reconfigure(configured)}).state;
        const byteAt = pos => Buffer.byteLength(source.slice(0, pos));
        const raw = rules(stock.parser.parse(source), byteAt);
        assert.deepEqual(raw, rules(parser.parse(source), byteAt));
        const projected = projectedOffsets(source).byteAt;
        const index = token => { const i = text.indexOf(token); assert(i >= 0); return i; };
        const clip = [projected(index(startAt)), projected(index(endAt) + endAt.length)];
        const pre = paint(selected, source), post = paint(tx.state, after);
        assert.deepEqual(paint(restored, after), post);
        assert.notDeepEqual(paint(reset, after), post);
        console.log(JSON.stringify({label, source, raw, configuredRaw: rules(configured.parser.parse(source), byteAt),
            stock: paint(EditorState.create({doc: source, extensions: stock}), source), pre, post, reset: paint(reset, after),
            clip, clipped: paint(state, source, clip), edit: [projected(from), projected(from + old.length), insert], after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
