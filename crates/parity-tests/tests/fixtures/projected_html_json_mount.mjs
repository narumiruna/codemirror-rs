// node crates/parity-tests/tests/fixtures/projected_html_json_mount.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'projected-html-json-mount-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Prec} = await load('@codemirror/state');
    const {defineLanguageFacet, ensureSyntaxTree, language, languageDataProp} = await load('@codemirror/language');
    const {html} = await load('@codemirror/lang-html');
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    const {php} = await load('@codemirror/lang-php');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })});

    const marker = new NodeProp();
    const alternate = defineLanguageFacet({wordChars: 'alternate-base'});
    const configured = jsonLanguage.configure({strict: true, props: [marker.add({JsonText: 'typed'})]}, 'embedded-json');
    const alternateRoot = configured.configure({props: [marker.add({JsonText: 'attribute'}),
        languageDataProp.add({JsonText: alternate})]});
    const baseFor = parser => html({nestedLanguages: [{tag: 'script',
        attrs: a => a.type === 'application/json' && a.mode === 'typed', parser}],
        nestedAttributes: [{name: 'data-json', parser: alternateRoot.parser}]});
    const ordinary = jsonLanguage.data.of({wordChars: 'ordinary'});
    const high = Prec.high(configured.data.of({wordChars: 'high'}));
    const alternateData = alternate.of({wordChars: 'alternate-entry'});
    // Each range records [UTF-16 start, UTF-16 end, byte start, byte end].
    const observe = (state, source, gap) => {
        const {byteAt} = projectedOffsets(source);
        const range = (from, to) => [from, to, byteAt(from), byteAt(to)];
        const outer = ensureSyntaxTree(state, state.doc.length, 500).prop(NodeProp.mounted);
        const origin = outer.overlay[0].from;
        const mounts = [], positions = new Set([0, state.doc.length]);
        for (const {from, to} of outer.overlay) {
            positions.add(from).add(to);
        }
        const text = state.doc.toString();
        for (let at = text.indexOf(gap); at !== -1; at = text.indexOf(gap, at + 1)) {
            positions.add(at + 2);
        }
        outer.tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            if (node.name !== 'ScriptText' && node.name !== 'Attribute') return;
            const child = node.tree?.prop(NodeProp.mounted);
            if (!child) return;
            for (const {from, to} of child.overlay ?? [{from: 0, to: node.to - node.from}]) {
                const start = origin + node.from + from, end = origin + node.from + to;
                mounts.push([range(start, end), child.tree.type.name, child.tree.type.prop(marker) ?? null]);
                positions.add(start - 1).add(start).add(start + 1).add(end - 1).add(end).add(end + 1);
            }
        }});
        const probes = [...positions].sort((a, b) => a - b).map(at => [at, byteAt(at), ...[-1, 1].map(side => {
            const get = key => state.languageDataAt(key, at, side);
            const active = jsonLanguage.isActiveAt(state, at, side);
            assert.equal(configured.isActiveAt(state, at, side), active);
            return [active, get('wordChars'), get('closeBrackets').map(data => data.brackets ?? null),
                get('indentOnInput').map(re => [' }', ' ]'].map(s => re.test(s))), get('autocomplete').length];
        })]);
        const regions = lang => lang.findRegions(state).map(r => range(r.from, r.to));
        assert.deepEqual(regions(jsonLanguage), regions(configured));
        return {
            language: state.facet(language).name,
            overlay: outer.overlay.map(({from, to}) => range(from, to)), mounts, probes,
            // For a raw child, findRegions includes gaps in the outer HTML overlay.
            // The native API returns the intersection with that overlay instead.
            json: regions(jsonLanguage), js: regions(javascriptLanguage),
        };
    };

    for (const [host, gap, withBase] of [
        ['jinja', '{{ title }}', base => jinja({base})],
        ['liquid', '{{ title }}', base => liquid({base})],
        ['php', '<?php echo "😀"; ?>', base => php({baseLanguage: base.language})],
    ]) {
        const support = withBase(baseFor(configured.parser));
        const open = (doc, extension = support) => EditorState.create({doc,
            extensions: [extension, ordinary, high, alternateData]});
        const script = (mode, body) => `<script type="application/json" mode="${mode}">${body}</script>`;
        const before = `漢😀${gap}\r\n` + script('typed', `\r\n{"clé😀${gap}星":"😀"}\r\n`) +
            `\r\n<p data-json='"😀"'>x</p>\r\n` + script('stock', '[true]');
        let source = before;
        const retained = open(before);
        const original = observe(retained, before, gap);
        emit({host, step: 'initial', source, ...original});
        let state = retained;
        for (const [step, mode, insert] of [['enter route', 'stock', 'typed'], ['leave route', 'typed', 'fallback']]) {
            const from = state.doc.toString().indexOf(`mode="${mode}"`) + 'mode="'.length;
            const to = from + mode.length;
            const {byteAt} = projectedOffsets(source);
            const edit = [from, to, byteAt(from), byteAt(to), insert];
            const transaction = state.update({changes: {from, to, insert}});
            source = projectInput(source, transaction);
            state = transaction.state;
            const result = observe(state, source, gap);
            assert.deepEqual(result, observe(open(source), source, gap), `${host}: ${step}`);
            emit({host, step, edit, source, ...result});
        }
        assert.deepEqual(observe(retained, before, gap), original);
        const edges = `漢😀\r\n${script('typed', `${gap}[true]${gap}`)}`;
        emit({host, step: 'body touches gaps', source: edges, ...observe(open(edges), edges, gap)});
        const empty = `漢😀\r\n${script('typed', gap)}`;
        const recovery = withBase(baseFor(configured.configure({strict: false}).parser));
        emit({host, step: 'empty raw body', source: empty, ...observe(open(empty, recovery), empty, gap)});

        for (const [body, removed, insert] of [
            [`[\r\n"é😀",${gap}true]`, 'true', 'undefined'],
            [`[true]${gap}`, ']', ''],
        ]) {
            const valid = `漢😀${gap}\r\n` + script('typed', body);
            const start = open(valid);
            const from = start.doc.toString().indexOf(removed);
            const to = from + removed.length;
            const {byteAt} = projectedOffsets(valid);
            const edit = [from, to, byteAt(from), byteAt(to), insert];
            const invalid = valid.replace(removed, insert);
            const result = run => {
                try {
                    const next = run();
                    ensureSyntaxTree(next, next.doc.length, 500);
                    return null;
                } catch (err) { return [err.name, err.message]; }
            };
            const openError = result(() => open(invalid));
            const updateError = result(() => start.update({changes: {from, to, insert}}).state);
            assert.deepEqual(openError, ['SyntaxError', `No parse at ${from}`]);
            assert.deepEqual(updateError, openError);
            emit({host, step: 'strict', source: valid, invalid, edit, openError, updateError});
            assert.equal(start.doc.toString(), valid.replace(/\r\n/g, '\n'));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
