// node crates/parity-tests/tests/fixtures/vue_recovery.mjs [archive-root]
// Check every archive against the SHA-512 pins before loading it.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    ['missing quotes', '<C :prop=row.name @click=go() v-if=10.5 :other=ok :hyphen=foo-bar :keyword=v-if />'],
    ['unquoted Unicode and HTML boundaries',
        'é\r\n<C :x=é.🦀 :y=é-🦀 :z=row[0] :w=a&amp;b />{{ tail }}', 'é-🦀'],
    ['malformed directive names', '<C :[row.key]="x" v-model2="y" :foo-bar="z" @="empty" />'],
    ['missing quote at EOF', '<C v-ok :[é]="🦀\r\n+ next'],
    ['empty and incomplete single-quoted values', "<C :empty='' /><C @open='"],
    ['missing value before the tag end', '<C :prop= >{{ tail }}'],
    ['extra equals before tag end', '<C :prop==>{{ tail }}'],
    ['extra equals with mixed whitespace', '舟\r\n<C :prop= =\r\n> {{ tail }}\r\n</C>'],
    ['extra equals in a plain attribute', '<C id==> {{ tail }}</C>'],
    ['final quoted directive value', '舟 😀\r\n<C :prop=\t"row.name" />{{ tail }}'],
    ['extra equals before a quoted directive value', '舟 😀\r\n<C :prop==\t"row.name" />{{ tail }}'],
    ['extra equals before an unquoted directive value', '<C :prop==row.name>{{ tail }}</C>'],
    ['ordinary attribute inside a Vue overlay', '<C v-1=row.name v-2=ok v-未知="é&amp;🦀'],
];

const root = mkdtempSync(join(realpathSync(tmpdir()), 'cm-vue-recovery.'));
try {
    const {load, installed, pins} = pinnedModules(resolve(process.argv[2] ?? root), root);
    const {vue} = await load('@codemirror/lang-vue');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const names = new Map();
    for (const [name, tag] of Object.entries(tags)) {
        if (typeof tag === 'function') continue;
        names.set(tag, name);
        for (const [modifier, apply] of Object.entries(tags)) {
            if (typeof apply === 'function') names.set(apply(tag), `${name}.${modifier}`);
        }
    }
    const highlighter = {style(list) {
        return list.map(tag => {
            assert(names.has(tag));
            return names.get(tag);
        }).join('+') || null;
    }};

    console.log(JSON.stringify({capture: '@codemirror/lang-vue attribute recovery (UTF-8 byte ranges)',
        pins: [...installed.keys()].sort().map(name => {
            const {version, integrity} = pins.get(name);
            return [name, version, integrity];
        })}));
    const support = vue();
    const create = doc => EditorState.create({doc, extensions: support});
    for (const [name, source, removeQuotes] of cases) {
        const {byteAt, units} = projectedOffsets(source);
        let state = create(source), edit;
        if (removeQuotes) {
            const value = `"${removeQuotes}"`;
            const before = source.replace(removeQuotes, value);
            const original = create(before);
            const from = original.doc.toString().indexOf(value);
            const to = from + value.length;
            const transaction = original.update({changes: {from, to, insert: removeQuotes}});
            assert.equal(transaction.newDoc.toString(), state.doc.toString());
            const offsets = projectedOffsets(before);
            edit = {before, from: offsets.byteAt(from), to: offsets.byteAt(to), insert: removeQuotes};
            state = transaction.state;
        }
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const expressions = [], highlights = [];
        const host = name.startsWith('extra equals') ? [] : undefined;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            host?.push([node.name, byteAt(node.from), byteAt(node.to)]);
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount || !['Attribute', 'Content'].includes(mount.tree.type.name)) return;
            assert.equal(mount.overlay, null);
            mount.tree.iterate({mode: IterMode.IgnoreMounts, enter(child) {
                const inner = child.tree?.prop(NodeProp.mounted);
                if (!inner || inner.tree.type.name !== 'SingleExpression') return;
                assert.equal(inner.overlay, null);
                expressions.push([byteAt(node.from + child.from), byteAt(node.from + child.to),
                    child.name === 'AttributeScript' ? 'Directive' : 'Interpolation']);
            }});
        }});
        highlightTree(tree, highlighter, (from, to, tag) => {
            const start = byteAt(from), end = byteAt(to);
            const last = highlights.at(-1);
            if (last?.[1] === start && last[2] === tag) last[1] = end;
            else highlights.push([start, end, tag]);
        });
        console.log(JSON.stringify({name, source, expressions, highlights, edit, host}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
