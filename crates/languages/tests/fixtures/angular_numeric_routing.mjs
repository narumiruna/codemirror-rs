// node angular_numeric_routing.mjs <offline npm archives> > angular_numeric_routing.jsonl
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';

assert.equal(process.argv.length, 3, 'provide local pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'angular-numeric-'));
try {
    // Use the existing Angular capture's version and integrity pins offline.
    const {pins} = JSON.parse(readFileSync(new URL('./angular_unit_syntax.jsonl', import.meta.url), 'utf8').split('\n', 1)[0]);
    for (const [name, version, integrity] of pins) {
        const archive = resolve(process.argv[2], name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.equal(`sha512-${createHash('sha512').update(readFileSync(archive)).digest('base64')}`, integrity, name);
        const dir = join(scratch, 'node_modules', name);
        mkdirSync(dir, {recursive: true});
        execFileSync('tar', ['-xf', archive, '--strip-components=1', '-C', dir]);
        const pkg = JSON.parse(readFileSync(join(dir, 'package.json')));
        assert.equal(pkg.name, name);
        assert.equal(pkg.version, version);
    }
    const load = name => import(pathToFileURL(join(scratch, 'node_modules', name, 'dist/index.js')));
    const {angular} = await load('@codemirror/lang-angular');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp, TreeBuffer, parseMixed} = await load('@lezer/common');
    const support = angular();
    const parser = support.language.parser;
    const [html, angularWrap] = parser.wrappers.map(w => w(null, null, [], []).nest);
    assert.equal(parser.wrappers.length, 2);
    const mixed = (...nests) => {
        const copy = parser.configure({});
        copy.wrappers = nests.map(parseMixed);
        return copy;
    };
    const mode = IterMode.ExcludeBuffers | IterMode.EnterBracketed;
    const topAt = (tree, at, side) => {
        let top;
        for (let n = tree.topNode; n; n = n.enter(at, side, mode)) if (n.type.isTop) top = n;
        return top;
    };
    const hosts = new Map([[support.language.data, 'H'], [cssLanguage.data, 'C'], [javascriptLanguage.data, 'J']]);
    const codeAt = (tree, at, side) => hosts.get(topAt(tree, at, side).type.prop(languageDataProp)) ?? '-';
    const layout = (tree, at = 0) => tree instanceof TreeBuffer
        ? ['buffer', at, at + tree.length, ...tree.buffer]
        : [tree.type.name, at, at + tree.length, tree.prop(NodeProp.mounted)?.tree.type.name ?? null,
            ...tree.children.map((c, i) => layout(c, at + tree.positions[i]))];
    const emit = row => console.log(JSON.stringify(row));
    const unsupported = [-3, -0.5, 0.5, 3, 5, NaN, Infinity, -Infinity];
    const standard = [-1, -0, 0, 1];

    const lateOnly = mixed((n, input) => angularWrap(n, input) ? null : html(n, input), angularWrap);
    const firstBoundary = mixed(html, (n, input) => html(n, input) ? null : angularWrap(n, input));
    for (const [tag, attr, oldRoot, body, hiddenCode] of [
        ['style', 'style="color:{{paint}}"', 'Styles', 'p{color:red}', 'C'],
        ['script', 'onclick="go(\'{{item}}\')"', 'Script', 'f()', 'J'],
    ]) {
        const doc = `<${tag} [x]="on" ${attr}>${body}</${tag}>`;
        const from = doc.indexOf(attr), to = from + attr.length;
        let packed = false;
        mixed().parse(doc).iterate({mode: IterMode.IgnoreMounts, enter(n) {
            if (n.name === 'Attribute' && n.from === from && n.to === to) packed = !n.tree;
        }});
        assert(packed, 'the unwrapped anchor starts inside a buffer');
        let target;
        const replay = mixed(html, (n, input) => {
            const result = angularWrap(n, input);
            if (n.name === 'Attribute' && input.read(n.from, n.to) === attr) {
                const before = n.tree.prop(NodeProp.mounted);
                assert.equal(before.tree.type.name, oldRoot);
                assert(before.overlay && before.bracketed);
                target = {from: n.from, to: n.to, tree: n.tree, valueStart: n.from + before.overlay[0].from};
            }
            return result;
        }).parse(doc);
        const stock = parser.parse(doc);
        assert.deepEqual(layout(replay), layout(stock));
        assert(target, tag);
        let sawTarget = false;
        replay.iterate({mode: IterMode.IgnoreMounts, enter(n) {
            if (n.name === 'Attribute' && n.from === target.from && n.to === target.to) {
                assert.equal(n.tree, target.tree, 'the second phase does not promote the anchor again');
                const after = n.tree.prop(NodeProp.mounted);
                assert.equal(after.tree.type.name, 'Attribute');
                assert.equal(after.overlay, null);
                assert.equal(after.bracketed, false);
                sawTarget = true;
            }
        }});
        assert(sawTarget);
        const late = lateOnly.parse(doc);
        assert.notDeepEqual(layout(stock), layout(late), 'delaying the overlapping anchor changes physical layout');
        assert.equal(codeAt(stock, target.valueStart, 0), '-', 'the old overlay no longer supplies data');
        const ifFirst = codeAt(firstBoundary.parse(doc), target.valueStart, 0);
        assert.equal(ifFirst, hiddenCode);
        const bodyStart = doc.indexOf('>') + 1;
        assert.equal(codeAt(stock, bodyStart, 0), 'H');
        const ifLate = codeAt(late, bodyStart, 0);
        assert.equal(ifLate, hiddenCode, 'promotion in the first phase controls entry at the body edge');
        emit({proof: tag, doc, anchor: [target.from, target.to], oldRoot,
            boundary: [target.valueStart, 0, '-', ifFirst], promotion: [bodyStart, 0, 'H', ifLate]});
    }

    const cases = [
        ['outer adjacency and EOF', ['{{x}}<script>f()</script>&amp;{{y}}']],
        ['disjoint bindings with stock body', ['<script [x]="a" onclick="go()">f()</script>']],
        ['same-anchor style and event', ['<p [x]="a" style="color:{{paint}}" onclick="go(\'{{item}}\')">{{text}}</p>']],
        ['overridden style before raw body', ['<style [x]="on" style="color:{{paint}}">p{color:red}</style>']],
        ['overridden event before raw body', ['<script [x]="on" onclick="go(\'{{item}}\')">f()</script>']],
        ['stock anchor before disjoint and overlapping replacements', ['<div style="color:red" title="{{note}}" onclick="go(\'{{item}}\')" [x]="name"><script>f()</script>{{x}}</div>']],
        ['quoted and unquoted HTML overlays', ['<i style=color:red onclick=f() onfocus="go()">plain</i>']],
        ['metadata masks and inner roots', ['<p title="a{{x}}b{{y}}c" (click)="go(); act()" #ref="item" *ngIf="ready" [(value)]="model">{{x}}{{y}}</p>']],
        ['multiple phases and dialects', ['{{x}}<script lang=ts>const x: number = 1</script><style>p{margin:0}</style><script type=importmap>{}</script>{{y}}']],
        ['empty HTML bodies', ['<script></script><script [x]="a"></script><style></style>']],
        ['stored break', ['<p [label]="item">{{ a', '.b }}{{x}}</p>']],
        ['UTF-16 offsets', ['<p [label]="`😀`">{{ "😀" }}</p>']],
        // A lone surrogate can prevent cold layout retention. Check only the fallback selectors here.
        ['lone surrogate inside attribute', ['<p [label]="`\ud800`">{{ x }}</p>'], true],
        ['unclaimed raw region', ['<script type=not-js>{{raw}}</script><b>{{x}}</b>']],
        ['long opener', ['<script [x]="a" title="' + 'a'.repeat(1025) + '" onclick="go(\'{{item}}\')">f()</script>']],
        ['long Angular content', ['<p>{{a}}' + 'x'.repeat(1025) + '{{b}}</p>']],
        ['no mounts', ['<!-- plain --><i/>']],
    ];
    for (const [name, lines, fallbackOnly] of cases) {
        const sides = [...standard, ...(fallbackOnly ? [] : [-2, 2, 4]), ...unsupported];
        const text = Text.of(lines);
        const doc = text.toString();
        const input = EditorState.create({doc: text, extensions: [support,
            ...[...hosts].map(([facet, trace]) => facet.of({trace}))]});
        const view = {state: input, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, text.length, 5000), name);
        const tree = syntaxTree(view.state);
        assert.equal(tree.length, text.length, name);
        assert.deepEqual(layout(tree), layout(parser.parse(doc)), `${name}: editor and cold parser`);
        let previous;
        const samples = [];
        for (let at = 0; at <= text.length + 2; at++) {
            const row = sides.map(side => {
                const trace = view.state.languageDataAt('trace', at, side);
                assert.deepEqual(trace, [...codeAt(tree, at, side)].filter(c => c !== '-'));
                const code = trace.join('') || '-';
                if (![-2, -1, 0, 1, 2, 4].includes(side)) assert.equal(code, 'H', name);
                return code;
            }).join('');
            if (row !== previous) samples.push([at, previous = row]);
        }
        emit({name, lines: lines.map(line => line.split('').map(c => c.charCodeAt(0))),
            sides: sides.map(side => Object.is(side, -0) ? '-0' : String(side)), samples});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
