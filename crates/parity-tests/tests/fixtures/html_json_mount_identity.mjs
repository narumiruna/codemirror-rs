// node crates/parity-tests/tests/fixtures/html_json_mount_identity.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'html-json-mount-identity-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Compartment, EditorState, Prec} = await load('@codemirror/state');
    const {defineLanguageFacet, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {html} = await load('@codemirror/lang-html');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const packages = ['@codemirror/state', '@codemirror/language', '@codemirror/lang-html',
        '@codemirror/lang-json', '@codemirror/lang-javascript', '@lezer/common', '@lezer/lr',
        '@lezer/html', '@lezer/json', '@lezer/javascript'].map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    });
    const emit = row => console.log(JSON.stringify(row));
    emit({packages});

    const marker = new NodeProp();
    const alternate = defineLanguageFacet({wordChars: 'alternate-base'});
    const configured = jsonLanguage.configure({strict: true, props: [
        marker.add({JsonText: 'configured'}),
    ]}, 'script-json');
    const alternateRoot = configured.configure({props: [
        marker.add({JsonText: 'alternate'}),
        languageDataProp.add({JsonText: alternate}),
    ]});
    const base = parser => html({nestedLanguages: [{tag: 'script',
        attrs: a => a.type === 'application/json' && a['data-mode'] === 'typed', parser}]});
    const data = new Compartment();
    const ordinary = jsonLanguage.data.of({wordChars: 'ordinary'});
    const high = Prec.high(configured.data.of({wordChars: 'high'}));
    const alternateData = alternate.of({wordChars: 'alternate-entry'});
    const initial = '漢😀\r\n<script type="application/json" data-mode="typed">\r\n{"clé":"😀"}\r\n</script>' +
        '\r\n<script type="application/json" data-mode="stock">[true]</script><p>x</p>';
    const open = (doc, support) => EditorState.create({doc, extensions: [support, ordinary,
        data.of(high), alternateData]});
    const observe = (state, source) => {
        assert.equal(state.facet(language).name, 'html');
        const {byteAt} = projectedOffsets(source);
        const range = ({from, to}) => [byteAt(from), byteAt(to)];
        const mounts = [], positions = [0, state.doc.length];
        syntaxTree(state).iterate({mode: IterMode.IgnoreMounts, enter(node) {
            if (node.name !== 'ScriptText') return;
            const child = node.tree.prop(NodeProp.mounted).tree;
            mounts.push([range(node), child.type.name, child.type.prop(marker) ?? null]);
            positions.push(node.from - 1, node.from, node.from + 1, node.to - 1, node.to, node.to + 1);
        }});
        const probes = positions.sort((a, b) => a - b).map(at => [byteAt(at), ...[-1, 1].map(side => {
            const get = key => state.languageDataAt(key, at, side);
            return {
                active: [jsonLanguage, configured].map(lang => lang.isActiveAt(state, at, side)),
                words: get('wordChars'),
                brackets: get('closeBrackets').map(data => data.brackets),
                indent: get('indentOnInput').map(re => [' }', ' ]'].map(s => re.test(s))),
                completions: get('autocomplete').length,
            };
        })]);
        return {
            mounts, probes,
            json: [jsonLanguage, configured].map(lang => lang.findRegions(state).map(range)),
            js: javascriptLanguage.findRegions(state).map(range),
        };
    };

    const support = base(configured.parser);
    const retained = open(initial, support);
    const before = observe(retained, initial);
    emit({step: 'stock', source: initial, ...observe(open(initial, html()), initial)});
    emit({step: 'alternate root', source: initial, ...observe(open(initial, base(alternateRoot.parser)), initial)});
    emit({step: 'configured', source: initial, ...before});
    let state = retained.update({effects: data.reconfigure([])}).state;
    emit({step: 'remove high data', source: initial, ...observe(state, initial)});
    let source = initial;
    for (const [step, from, to, insert] of [
        ['enter route', 'data-mode="stock"', 'stock', 'typed'],
        // Leave the MIME type unchanged, but shift the source bytes of both mounts.
        ['leave route', 'data-mode="typed"', 'typed', 'fallback'],
    ]) {
        const at = state.doc.toString().indexOf(from) + 'data-mode="'.length;
        const spec = {from: at, to: at + to.length, insert};
        assert.equal(state.doc.sliceString(spec.from, spec.to), to);
        const {byteAt} = projectedOffsets(source);
        const edit = [byteAt(spec.from), byteAt(spec.to), insert];
        const transaction = state.update({changes: spec});
        source = projectInput(source, transaction);
        state = transaction.state;
        const result = observe(state, source);
        const fresh = open(source, support).update({effects: data.reconfigure([])}).state;
        assert.deepEqual(result, observe(fresh, source), step);
        emit({step, edit, source, ...result});
    }
    assert.deepEqual(observe(retained, initial), before);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
