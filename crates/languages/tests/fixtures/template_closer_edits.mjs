// node template_closer_edits.mjs target/cm-reference/archives > template_closer_edits.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'template-closers-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, LanguageSupport} = await load('@codemirror/language');
    const {NodeProp, IterMode} = await load('@lezer/common');
    const {javascriptLanguage: js} = await load('@codemirror/lang-javascript');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    Date.now = () => 1;
    for (const mode of ['jinja', 'liquid', 'php', 'php-program']) {
        const kind = mode.split('-')[0], plain = mode === 'php-program';
        const api = await load('@codemirror/lang-' + kind);
        assert.deepEqual(Object.keys(api).sort(), [kind, kind + 'Language',
            ...kind === 'php' ? [] : ['closePercentBrace', kind + 'CompletionSource']].sort());
        const stock = api[kind](plain ? {plain} : {}), slot = new Compartment();
        const custom = api[kind](kind === 'php' ? {baseLanguage: js,plain} : {base: new LanguageSupport(js)});
        if (kind !== 'php') {
            assert.equal(stock.language, api[kind + 'Language']);
            const s = EditorState.create({doc:'<p>{{ x }}</p>', extensions:slot.of(stock)});
            const next = s.update({effects:slot.reconfigure(api[kind + 'Language'])}).state;
            assert.equal(ensureSyntaxTree(s,s.doc.length,5000), ensureSyntaxTree(next,next.doc.length,5000));
        }
        const extensions = [slot.of(stock), js.data.of({probe:'J'}), htmlLanguage.data.of({probe:'H'})];
        const gap = kind === 'php' ? '<?= $x ?>' : '{{ x }}';
        const samples = plain ? [
            ['f($x); ?>\n<div>\n<?= $x ?> ok\n</div>', ')'],
            ['if ($x) { ?><main>\n<p>x</p>\n<?php } ?></main>', '}'],
        ] : [
            [`<script>let t = 'a${gap}b';\ncall(t);\n</script>`, kind === 'php' ? '?>' : '}}'],
            ...kind === 'php' ? [
                ['<div><?php if ($x) { ?>\n<b>ok</b>\n<?php } ?></div>', '}'],
                ['<?php if ($x) { ?><div>\n<b>ok</b>\n</div><?php } ?>', '}'],
                ['<section><?php f(1, 2); ?>\nabc\n</section>', ')'],
            ] : [
                ['<div>{% if x %}\n<b>ok</b>\n{% endif %}</div>', '%}'],
                ['{% if x %}<div>\n<b>ok</b>\n</div>{% endif %}', '%}'],
                ['<p>{{ data[0] }}\n<div>tail</div></p>', ']'],
                ['{% if x %}<div>\n<b>ok</b>\n{% endif %}</div>', '%}'],
                ['<div>{% if x %}\n<b>ok</b>\n</div>{% endif %}', '%}'],
                ['{% raw %}<b>\n{{ x }}\n</b>{% endraw %}', 'endraw'],
                ...kind === 'jinja' ? [['<b>{# note #}\n</b>', '#}']] : [],
            ],
        ];
        function snapshot(state) {
            const tree = ensureSyntaxTree(state, state.doc.length, 5000);
            function nodes(tree, offset) {
                const rows = [];
                tree.iterate({mode: IterMode.IgnoreMounts, enter(n) {rows.push([n.name, offset+n.from, offset+n.to]);}});
                return rows;
            }
            const base = tree.prop(NodeProp.mounted), ranges = base?.overlay?.map(r => [r.from,r.to]) || [];
            const mounts = [];
            if (base) base.tree.iterate({mode: IterMode.IgnoreMounts, enter(n) {
                const m = n.tree?.prop(NodeProp.mounted);
                if (m) mounts.push(nodes(m.tree, ranges[0][0] + n.from + (m.overlay?.[0]?.from || 0)));
            }});
            const lines = [];
            for (let i = 1; i <= state.doc.lines; i++) {
                const {from,to} = state.doc.line(i), f = foldable(state, from, to);
                lines.push([from,to,f && [f.from,f.to],getIndentation(state,from)]);
            }
            let active = '';
            for (let p = 0; p <= state.doc.length; p++) for (const side of [-1,0,1]) active += state.languageDataAt('probe', p, side)[0] || '-';
            return {outer:nodes(tree,0),ranges,base:base ? nodes(base.tree,ranges[0][0]) : [],mounts,lines,active};
        }
        for (const [doc,token] of samples) {
            const at = doc.indexOf(token), state = EditorState.create({doc,extensions});
            const before = snapshot(state);
            const edited = state.update({changes:{from:at,to:at+token.length}}).state;
            const after = snapshot(edited);
            const switched = edited.update({effects:slot.reconfigure(custom)}).state;
            const configured = snapshot(switched);
            assert.deepEqual(snapshot(switched.update({effects:slot.reconfigure(stock),changes:{from:at,insert:token}}).state),before);
            console.log(JSON.stringify({kind:mode,doc,at,token,before,after,configured}));
        }
    }
} finally { rmSync(root, {recursive:true, force:true}); }
