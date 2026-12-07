// node xml_recovery_sweep.mjs <offline archive root> > xml_recovery_sweep.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'xml-recovery-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {NodeProp, IterMode} = await load('@lezer/common');
    const parser = xmlLanguage.parser, strict = parser.configure({strict: true});
    const yaml = yamlFrontmatter({content: xmlLanguage}).language.parser;
    function digest(tree) {
        let depth = 0, errors = 0, count = 0, hash = 2166136261;
        tree.iterate({enter(n) {
            count++; errors += +n.type.isError;
            for (const b of Buffer.from(`${depth++}:${n.name}:${n.from}:${n.to};`)) hash = Math.imul(hash ^ b, 16777619);
        }, leave() { depth--; }});
        return [count, errors, hash >>> 0];
    }
    const cases = [
        ...[2795, 2798, 2800, 3100, 10000].map(n => ['', '<a>', n, '', '</a>', n]),
        ['<r>', '<', 128, '', '', 0], ['', 'a<b ?& ', 640, '', '', 0],
        ['<r>', '<', 192, '', '', 0], ['<r>', '<', 2800, '', '', 0],
        ['<r>', '<', 1024, '</r>', '', 0], ['<r>', '<', 2800, '</r>', '', 0],
        ['', 'a<b ?& ', 1400, '', '', 0], ['<r ', 'x y= ', 128, '/>', '', 0],
        ['<r ', 'x y= ', 1024, 'v="text &amp; more"/>', '', 0],
        ['<a x="', '&bad ', 128, '', '', 0],
        ['<root><!--', 'x', 1048577, '--><b x=1 )/></root>', '', 0],
    ];
    for (const parts of cases) {
        const [a,b,n,c,d,m] = parts, doc = a + b.repeat(n) + c + d.repeat(m);
        let error = null;
        try { strict.parse(doc); } catch (e) { const match = /^No parse at (\d+)$/.exec(e.message); if (!match) throw e; error = +match[1]; }
        const stages = [];
        if (b === '<' && n === 192 || b === 'x y= ' && n === 128) {
            for (const cutoff of [25, Math.floor(doc.length / 2)]) {
                const partial = parser.startParse(doc);
                partial.stopAt(cutoff);
                let tree;
                while (!(tree = partial.advance())) {}
                stages.push([cutoff,digest(tree)]);
            }
        }
        const blocker = b === 'a<b ?& ' && n > 640 ? 'deep-recovery-packing' : null;
        console.log(JSON.stringify({parts, layout: digest(parser.parse(doc)), error, stages, blocker}));
    }
    // Split a delimiter, a tag matcher lookup, or an unfinished attribute in
    // every possible place. The outer YAML grammar selects the XML body.
    for (const body of ['<r><a></r>', '<a x=( )/>', '<a x="&bad &#31; ', '<!--a--><?pi?><![CDATA[x]]>', '<r ' + 'x y= '.repeat(12) + 'x="123 &amp;" y=\'"z\'/> ']) {
        const head = 'xx---\nx: 1\n---\n', gap = '\n> <wrong/>', layouts = [];
        for (let i = 1; i < body.length; i++) {
            const doc = head + body.slice(0, i) + gap + body.slice(i);
            const ranges = [{from: 2, to: head.length + i}, {from: head.length + i + gap.length, to: doc.length}];
            const tree = yaml.parse(doc, [], ranges);
            tree.iterate({mode: IterMode.IgnoreMounts, enter(n) {
                if (n.name === 'Body') layouts.push([n.from,n.to,digest(n.tree.prop(NodeProp.mounted).tree)]);
            }});
        }
        if (layouts.length !== body.length - 1) throw new Error(body);
        console.log(JSON.stringify({head, gap, body, layouts}));
    }
} finally { rmSync(dir, {recursive: true, force: true}); }
