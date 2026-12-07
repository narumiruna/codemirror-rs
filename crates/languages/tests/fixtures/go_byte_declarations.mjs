// node go_byte_declarations.mjs <offline-archive-root> > go_byte_declarations.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'go-byte-decls-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {goLanguage} = await load('@codemirror/lang-go');
    const {IterMode, NodeProp, TreeFragment} = await load('@lezer/common');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const count = 600, line = 'var value = "π🦀"\n';
    const source = 'package p\n' + line.repeat(count);
    const old = goLanguage.parser.parse(source);
    const insert = 'renamed';
    const fragments = TreeFragment.applyChanges(TreeFragment.addTree(old),
        [{fromA: 8, toA: 9, fromB: 8, toB: 8 + insert.length}]);
    const next = goLanguage.parser.parse(source.slice(0, 8) + insert + source.slice(9), fragments);
    function declarations(tree) {
        const found = [];
        tree.iterate({enter(cursor) {
            if (cursor.name === 'VarDecl') {
                const node = cursor.node;
                found.push([node.tree ?? node.context.buffer, node.index ?? -1]);
            }
        }});
        assert.equal(found.length, count);
        return found;
    }
    const before = declarations(old);
    const shared = declarations(next).flatMap(([object, index], i) =>
        object === before[i][0] && index === before[i][1] ? [i] : []);
    assert(shared.length > 0 && shared.length < count);
    const header = '---\nkey: abc\n---\n';
    const parser = yamlFrontmatter({content: goLanguage.configure({strict: true})}).language.parser;
    let doc = header + source, outer, prior = [];
    const frontmatter = [];
    const pkg = header.length + ('longer'.length - 'abc'.length) + 8;
    for (const change of [null, [9, 12, 'longer'], [pkg, pkg + 1, insert]]) {
        let fragments = [];
        if (change) {
            const [from, to, text] = change;
            fragments = TreeFragment.applyChanges(TreeFragment.addTree(outer),
                [{fromA: from, toA: to, fromB: from, toB: from + text.length}]);
            doc = doc.slice(0, from) + text + doc.slice(to);
        }
        outer = parser.parse(doc, fragments);
        let mount;
        outer.iterate({mode: IterMode.IgnoreMounts, enter(n) {
            if (n.name === 'Body') mount = n.tree.prop(NodeProp.mounted).tree;
        }});
        const objects = [], pairs = [];
        let hash = 2166136261;
        const word = w => { hash = Math.imul(hash ^ w, 16777619); };
        function walk(t, at, d) {
            const j = prior.indexOf(t), i = objects.push(t) - 1;
            if (j >= 0) pairs.push([i, j]);
            for (const x of [d, t.children ? t.type.id : -1, at, at + t.length,
                t.children ? t.prop(NodeProp.lookAhead) ?? 0 : 0]) word(x);
            if (t.children) t.children.forEach((c, k) => walk(c, at + t.positions[k], d + 1));
            else for (const w of t.buffer) word(w);
        }
        walk(mount, 0, 0);
        frontmatter.push({change, pairs, physical: [objects.length, hash >>> 0]});
        prior = objects;
    }
    assert(frontmatter.slice(1).every(s => s.pairs.length));
    const errorAt = doc.lastIndexOf('"π🦀"');
    assert.throws(() => parser.parse(doc.slice(0, errorAt) + '@' + doc.slice(errorAt)),
        {name: 'SyntaxError', message: `No parse at ${errorAt}`});
    console.log(JSON.stringify({count, line, insert, shared, header, frontmatter, errorAt}));
} finally { rmSync(dir, {recursive: true, force: true}); }
