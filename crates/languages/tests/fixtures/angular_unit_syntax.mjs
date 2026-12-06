// node angular_unit_syntax.mjs <local npm archives> > angular_unit_syntax.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'angular-unit-syntax-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const lines = doc => Array.from({length: doc.lines}, (_, i) => units(doc.line(i + 1).text));
const emit = row => console.log(JSON.stringify(row));

try {
    const {load, pins, installed} = pinnedModules(archives, scratch, {offline:true});
    const {angular, angularLanguage} = await load('@codemirror/lang-angular');
    const {html, htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, language, languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {cursorSyntaxLeft, cursorSyntaxRight, selectParentSyntax} = await load('@codemirror/commands');
    const {Direction} = await load('@codemirror/view');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {javascriptLanguage, typescriptLanguage, jsxLanguage} = await load('@codemirror/lang-javascript');
    assert.equal(pins.get('@codemirror/lang-angular').version, '0.1.4');
    emit({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    const slot = new Compartment();
    const angularSupport = angular();
    assert.equal(angularSupport.language, angularLanguage);
    const htmlSupport = html();
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function create(source, primary = angularSupport, fallback = []) {
        return complete(EditorState.create({doc: Text.of(source), extensions: [
            slot.of(primary), fallback, EditorState.lineSeparator.of('|'),
            htmlLanguage.data.of({probe:'H'}), cssLanguage.data.of({probe:'C'}),
            javascriptLanguage.data.of({probe:'J'}),
        ]}));
    }
    function dataAt(state, tree, providers, at, side) {
        tree.resolve(0, 1);
        tree.resolveInner(0, 1);
        const repeat = rows => Array.from({length: providers}, () => rows).flat();
        const probes = state.languageDataAt('probe', at, side);
        const probe = probes[0] ?? '-';
        assert.deepEqual(probes, repeat(probe === '-' ? [] : [probe]));
        assert.deepEqual(state.languageDataAt('closeBrackets', at, side).map(row => row.brackets), repeat({
            H: [['[', '{', '"']], J: [['(', '[', '{', "'", '"', '`']],
        }[probe] ?? []));
        const comments = state.languageDataAt('commentTokens', at, side);
        const block = (open, close) => ({open, close});
        const js = {line:'//', block:block('/*', '*/')};
        const entry = probe === 'J' && comments[0]?.block.open === '{/*' ? 'X' : probe;
        assert.deepEqual(comments, repeat({H:[{block:block('<!--', '-->')}], C:[{block:block('/*', '*/')}],
            J:[js], X:[{block:block('{/*', '*/}')}, js]}[entry] ?? []));
        return entry;
    }
    function rows(tree) {
        const nodes = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            nodes.push([depth++, node.type.id, node.name, node.from, node.to]);
        }, leave() { depth--; }});
        return nodes;
    }
    function inspect(label, state, transition) {
        const doc = state.doc, tree = syntaxTree(state);
        assert.equal(tree.length, doc.length);
        const templates = [], htmlMounts = [];
        const mounted = node => node.tree?.prop(NodeProp.mounted);
        function entry(node, mount, offset) {
            const {overlay, tree, parser} = mount;
            assert(!overlay || overlay.length === 1);
            const from = offset + node.from + (overlay?.[0].from ?? 0);
            const to = offset + (overlay ? node.from + overlay[0].to : node.to);
            assert.equal(tree.length, to - from);
            let dialect;
            if (tree.type.prop(languageDataProp) === javascriptLanguage.data) {
                dialect = [['ts', typescriptLanguage], ['js', javascriptLanguage], ['jsx', jsxLanguage]]
                    .find(([, language]) => language.parser.dialect.source === parser.dialect.source)?.[0];
                assert(dialect);
            }
            return {range: [from, to], lines: lines(doc.slice(from, to)),
                ...(dialect && {dialect}), nodes: rows(tree)};
        }
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = mounted(node);
            if (!mount) return;
            const top = mount.tree.type.name;
            if (top !== 'Content' && top !== 'Attribute') {
                htmlMounts.push(entry(node, mount, 0));
                return mount.overlay ? undefined : false;
            }
            assert.equal(mount.overlay, null);
            const scripts = [];
            mount.tree.iterate({mode: IterMode.IgnoreMounts, enter(child) {
                const script = mounted(child);
                if (!script) return;
                assert.equal(script.overlay, null);
                scripts.push(entry(child, script, node.from));
                return false;
            }});
            templates.push({...entry(node, mount, 0), scripts});
            return false;
        }});
        const active = state.facet(language) === angularLanguage;
        let services, data, neutral, dataProviders;
        if (active) {
            dataProviders = state.facet(EditorState.languageData).length;
            const offsets = Array.from({length: doc.length + 1}, (_, at) => at);
            const dataAtSide = (at, side) => dataAt(state, tree, dataProviders, at, side);
            data = offsets.flatMap(at => [-1, 1].map(side => dataAtSide(at, side))).join('');
            neutral = offsets.map(at => dataAtSide(at, 0)).join('');
            const fresh = () => create(doc.toJSON());
            const pair = span => span ? [span.from, span.to] : null;
            const folds = [], indents = [];
            for (let n = 1; n <= doc.lines; n++) {
                const line = doc.line(n);
                folds.push(pair(foldable(fresh(), line.from, line.to)));
                indents.push(getIndentation(fresh(), line.from));
            }
            const positions = [...new Set([0, doc.length, ...templates.flatMap(mount => [...mount.range, ...mount.scripts.flatMap(script => script.range)]),
                ...htmlMounts.flatMap(mount => mount.range)])];
            const parents = positions.map(at => {
                const selected = fresh().update({selection: {anchor:at}}).state;
                let result = null;
                selectParentSyntax({state:selected, dispatch(tr) { result = pair(tr.state.selection.main); }});
                return [at, result];
            });
            const brackets = positions.flatMap(at => [-1, 1].map(side => {
                const hit = matchBrackets(fresh(), at, side);
                return [at, side, hit ? [pair(hit.start), pair(hit.end), hit.matched] : null];
            }));
            const motions = positions.map(at => [at, [cursorSyntaxLeft, cursorSyntaxRight].map(command => {
                const selected = fresh().update({selection: {anchor: at}}).state;
                let result = null;
                command({state: selected, textDirectionAt: () => Direction.LTR, dispatch(tr) {
                    result = tr.state.selection.main.head;
                }});
                return result;
            })]);
            services = {folds, indents, parents, brackets, motions};
        }
        emit({label, transition, active, lines: lines(doc), host: rows(tree), htmlMounts, templates, services, dataProviders, data, neutral});
    }

    const source = [
        '<Panel/><p title="a&amp;{{ user.name }}" [value]="model?.name" [(item)]=\'pick\' (click)="if (ok) go($event)"',
        ' #item="input" *ngIf="visible" role=button>{{}}🦀{{ user.name }}&amp;{{ user }} plain</p>',
        '<textarea>{{ untouched }}</textarea>',
        '<script lang=ts>const x: number = 1; const raw = "{{ignore}}";</script>',
        '<script type=application/json>{"s":"{{ignore}}"}</script><style>p{color:red}</style>',
        '<a onclick="go()" style="color:red" data-x="{{ item }}">text</a>',
    ];
    inspect('mixed roots', create(source));
    inspect('literal units in mounted script', create([
        '<p [label]="`🦀\ud800\r\n',
        '\udc00`">{{ user',
        '.name }}</p>',
    ]));
    inspect('mixed wrapper precedence', create([
        '<a onclick="go(\'{{value}}\')" style="color:{{ color }}" [x]="flag as T">plain</a>',
        '<script>const x = "{{no}}";</script><style>/* {{no}} */</style><!-- {{no}} -->',
    ]));
    inspect('recovery and empty bodies', create([
        '<p [value="model" (click)=\'\' #el="" [empty]="" (blur)= title=x>{{',
        '  item',
    ]));

    inspect('stock mount edges and JSX comments', create([
        '<script type=text/jsx><Widget>abcdefghijklmnopqrstuvwxyz</Widget></script>',
        '<p style="color:red" onclick="go()" onfocus=run()>plain</p><i style=color:red></i>',
        '<script></script><style [x]="a">p{}</style>',
        '<script onclick="go({{x}})">f()</script><script [x]="x" onclick="go()">f()</script>',
        '<script data-note="{{x}}">f()</script><script [x]="a">f()',
    ]));

    const initial = create(['<Panel/>{{ "🦀\ud800', 'a\udc00" }}'], angularSupport, htmlSupport);
    inspect('initial winner', initial);
    const selected = complete(initial.update({selection: {anchor: 2}}).state);
    assert.equal(syntaxTree(selected), syntaxTree(initial));
    inspect('selection only', selected, {selection: 2});
    const from = initial.doc.toString().indexOf('🦀') + 1;
    const edited = complete(selected.update({changes: {from, to: from + 1}}).state);
    inspect('delete half a surrogate pair', edited, {edit: [from, from + 1]});
    const disabled = complete(edited.update({effects: slot.reconfigure([])}).state);
    inspect('fall back to HTML', disabled, {angular: false});
    const incoming = {from: 0, insert: '<p [title]="word" />|'};
    const enabled = complete(disabled.update({changes: incoming, effects: slot.reconfigure(angularSupport)}).state);
    inspect('enable Angular on edited state', enabled, {angular: true, insert: units(incoming.insert)});
    inspect('retained initial', initial, {retain: true});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
