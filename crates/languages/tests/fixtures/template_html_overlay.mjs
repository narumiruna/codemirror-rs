// node template_html_overlay.mjs <offline npm archive root> > template_html_overlay.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'template-html-overlay.'));
const units = source => source.split('').map(ch => ch.charCodeAt(0));
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // The shared loader verifies SHA512 for the wrapper and all runtime dependencies.
    // Require local archives first so that it cannot fall back to a download.
    for (const {name, version} of pins.values()) {
        const file = `${name.split('/').at(-1)}-${version}.tgz`;
        const path = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(path), `missing offline archive: ${path}`);
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {jinjaLanguage} = await load('@codemirror/lang-jinja');
    const {liquidLanguage} = await load('@codemirror/lang-liquid');
    emit({kind: 'pins', packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    function nodes(tree, origin = 0, ranges = null) {
        const result = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const from = node.from + origin, to = node.to + origin;
            const row = [depth++, node.type.id, node.name, from, to, node.type.isError];
            if (ranges) row.push(ranges.map(([start, end]) => [Math.max(from, start), Math.min(to, end)])
                .filter(([start, end]) => start < end));
            result.push(row);
        }, leave() { depth--; }});
        return result;
    }

    function snapshot(lang, doc) {
        const source = doc.toString();
        // Run the actual stock wrapper, from scratch, on the exact document units.
        // Observe the mount, not a second implementation of the wrapper predicate.
        const tree = lang.parser.parse(source);
        const mount = tree.prop(NodeProp.mounted);
        let html = null;
        if (mount) {
            assert.equal(mount.tree.type.name, 'Document');
            const ranges = mount.overlay.map(({from, to}) => [from, to]);
            html = {ranges, nodes: nodes(mount.tree, ranges[0][0], ranges)};
        }
        return {units: units(source), outer: nodes(tree), html};
    }

    const common = [
        ['empty', ['']],
        ['only template syntax', ['{{ value }}{% if check %}{{ next }}{% endif %}']],
        ['nonzero origin with excluded prefix and suffix', ['{{ pre }}<br>{{ post }}']],
        ['split name, attribute, entity and surrogate halves', [
            '{{ pre }}<di{{ tag }}v da{{ name }}ta-x="a\ud83d{{ expr }}\ude00&am{{ skip }}p;\ud800"',
            ' b=c{{ skip }}\udc00>inside</di{{ close }}v>{{ post }}',
        ]],
        ['nested conditional and both kinds of line breaks', [
            '{% if yes %}<b a="\r\ncontent\r',
            '\ud800{{ value }}\udc00">', '',
            '{% else %}<span>😀</span>{% endif %}</b>',
        ]],
        ['raw HTML bodies and attributes stay HTML leaves', [
            '<script>const x = "\ud800{{ value }}\udc00";</scr{{ ignored }}ipt>',
            '<style>p { color: red }</style><p onclick="f({{ v }})" style="color: red">x</p>',
        ]],
        ['broken HTML with a zero-width error', ['{{ pre }}<p x="{{ hole }}\ud800']],
    ];
    const specific = {
        jinja: [
            ['raw body includes interpolation-looking text', [
                '{# <skip> #}{%- raw -%}<b a="{{ x }}">\ud800',
                '\udc00</b>{% endraw -%}{# <skip> #}',
            ]],
            ['dashed raw closer is part of Jinja raw text', [
                '{% raw %}<b>{{ x }}</b>{%- endraw -%}{# <i>still raw</i> #}',
            ]],
            ['comment gap inside an attribute', ['<b a="p{# <skip> #}q">x</b>']],
        ],
        liquid: [
            ['raw expressions are literal only inside raw', [
                '{{ "<skip>" }}{%- raw -%}<b a="{{ x }}">{% echo y %}\ud800',
                '\udc00</b>{%- endraw -%}{{ "<skip>" }}',
            ]],
            ['comments are not raw HTML', [
                '<b a="p{% comment %} <skip>{{ x }}',
                '<skip>{% endcomment %}q{% # <skip> %}">x</b>',
            ]],
            ['table directive, nested raw and row expressions', [
                '{% tablerow item in values cols: 2 %}<table><tr><td>{{ tablerowloop.index }}',
                '{% raw %}<i>{{ literal }}</i>{% endraw %}{{ item.name }}</td></tr></table>{% endtablerow %}',
            ]],
            ['line-mode table directive stays in the template gap', [
                '<b a="p{% liquid', 'tablerow item in values', '  echo "<skip>"',
                'endtablerow', '%}q">x</b>',
            ]],
        ],
    };
    for (const lang of [jinjaLanguage, liquidLanguage]) {
        const grammar = lang.name;
        for (const [label, lines] of [...common, ...specific[grammar]]) {
            emit({kind: 'source', grammar, label, lines: lines.map(units),
                before: snapshot(lang, Text.of(lines))});
        }

        const lines = ['{{ pre }}<a x="😀\r', 'before">x</a>{{ post }}'];
        const doc = Text.of(lines);
        const at = doc.toString().indexOf('😀') + 1;
        // Replace a proposed deletion of the low surrogate with a template gap
        // and the original low surrogate on its other side.
        const acceptedLines = ['{{ v }}\ude00'];
        const accepted = {from: at, to: at + 1, insert: Text.of(acceptedLines)};
        const filtered = EditorState.create({doc, extensions: [EditorState.lineSeparator.of('|'),
            EditorState.transactionFilter.of(tr => tr.docChanged ? {changes: accepted} : tr)]});
        const after = filtered.update({changes: {from: at, to: at + 1}}).state;
        const atBreak = after.doc.line(1).to;
        // Also replace a stored break with literal CR/LF plus a new stored break.
        const insert = ['\r\n', 'next'];
        const joined = after.update({changes: {from: atBreak, to: atBreak + 1, insert: Text.of(insert)},
            filter: false}).state;
        emit({kind: 'edit', grammar, lines: lines.map(units), at, accepted: acceptedLines.map(units),
            before: snapshot(lang, doc),
            after: snapshot(lang, after.doc), followUp: {at: atBreak, lines: insert.map(units),
                after: snapshot(lang, joined.doc)}});
        assert.equal(filtered.doc, doc);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
