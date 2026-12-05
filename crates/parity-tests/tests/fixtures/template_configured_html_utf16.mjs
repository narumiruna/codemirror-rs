// node template_configured_html_utf16.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'template-configured-html-'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const bounds = ({from, to}) => [from, to];
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {LanguageSupport, defineLanguageFacet, forceParsing, languageDataProp, syntaxTree} = await load('@codemirror/language');
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 1000));
        return view.state;
    }
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {html, htmlLanguage} = await load('@codemirror/lang-html');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    const {php} = await load('@codemirror/lang-php');
    const marker = new NodeProp();
    const alternateData = defineLanguageFacet({probe: 'A'});
    const customData = defineLanguageFacet({probe: 'C'});
    const j = (name, facet, strict) => jsonLanguage.parser.configure({strict, props: [
        marker.add({JsonText: name}), ...(facet ? [languageDataProp.add({JsonText: facet})] : []),
    ]});
    const typed = attrs => attrs.type === 'application/json' && attrs['data-mode'] === 'typed';
    const rule = (attrs, parser) => ({tag: 'script', attrs, parser});
    const first = rule(attrs => typed(attrs) && attrs['data-key'] === '&amp;\ud800', j('strict JSON', null, true));
    const second = rule(typed, j('alternate JSON', alternateData, false));
    const base = html({selfClosingTags: true, nestedLanguages: [first, second]});
    const markedBase = new LanguageSupport(base.language.configure({props: [marker.add({Document: 'custom HTML'})]}), base.support);
    const strictBase = new LanguageSupport(markedBase.language.configure({strict: true}), base.support);
    const alternate = new LanguageSupport(base.language.configure({props: [marker.add({Document: 'alternate HTML'}),
        languageDataProp.add({Document: customData})]}), base.support);
    const langData = [htmlLanguage, javascriptLanguage, jsonLanguage].map((language, index) =>
        language.data.of({probe: ['H', 'J', 'N'][index]}));
    for (const [grammar, configure, gap] of [
        ['jinja', base => jinja(base ? {base} : {}), '{{ val }}'],
        ['liquid', base => liquid(base ? {base} : {}), '{{ val }}'],
        ['php', base => php(base ? {baseLanguage: base.language} : {}), '<?= $val ?>'],
    ]) {
        const rows = [];
        const slot = new Compartment();
        const lines = [`${gap}<unit/>`,
            '<script type="application/json" data-mode="typed" data-key="&amp;\ud800">',
            ` {"cle😀": "a${gap}b", "k": 1}`, '</script>',
            '<script type=application/json data-mode=stock>[2]</script>', '<div>live</div>'];
        let state = complete(EditorState.create({doc: Text.of(lines), extensions: [slot.of(configure()), langData,
            EditorState.lineSeparator.of('::')]}));
        const tags = (tree, offset) => {
            const result = [];
            let depth = 0;
            tree.iterate({mode: IterMode.IgnoreMounts, enter({name, from, to}) {
                result.push([depth++, name, from + offset, to + offset]);
            }, leave() { depth--; }});
            return result;
        };
        function observe(previous, action) {
            previous = complete(previous);
            const mount = syntaxTree(previous).prop(NodeProp.mounted);
            const from = mount.overlay[0].from;
            const regions = mount.overlay.map(bounds);
            const mounts = [];
            mount.tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
                const child = node.tree?.prop(NodeProp.mounted);
                if (!child) return;
                const origin = from + node.from + (child.overlay?.[0].from ?? 0);
                mounts.push({tree: tags(child.tree, origin), marker: child.tree.type.prop(marker) ?? null});
            }});
            const data = Array.from({length: previous.doc.length + 1}, (_, pos) => [-1, 1].map(side =>
                previous.languageDataAt('probe', pos, side)[0] ?? '-').join('')).join('');
            const position = previous.doc.toString().indexOf('live');
            rows.push({...action, tree: tags(mount.tree, from), marker: mount.tree.type.prop(marker) ?? null,
                mounts, regions, data, activeHtml: htmlLanguage.isActiveAt(previous, position, -1),
                completions: previous.languageDataAt('autocomplete', position, -1).length,
                scopeRegions: [htmlLanguage, javascriptLanguage, jsonLanguage].map(language => language.findRegions(previous).map(bounds))});
        }
        observe(state, {configure: 'stock'});
        const replace = language => { state = complete(state.update({effects: slot.reconfigure(configure(language))}).state); };
        replace(markedBase);
        const retained = state;
        observe(state, {configure: 'configured'});
        assert.deepEqual(rows[0].mounts.map(mount => mount.tree[0][1]), ['SingleExpression', 'SingleExpression']);
        assert.deepEqual(rows[1].mounts.map(mount => mount.marker), ['strict JSON', null]);
        function reject(previous, from, to, insert) {
            let fail;
            try { complete(previous.update({changes: {from, to, insert}}).state); }
            catch (error) { fail = Number(/at (\d+)/.exec(error.message)?.[1]); }
            assert(Number.isInteger(fail));
            return {reject: [from, to, units(insert)], fail};
        }
        const colon = state.doc.toString().indexOf('"k":') + 3;
        rows.push(reject(state, colon, colon + 1, ''));
        const offset = state.doc.toString().indexOf('data-mode=stock') + 'data-mode='.length;
        state = complete(state.update({changes: {from: offset, to: offset + 5, insert: 'typed'}}).state);
        observe(state, {edit: [offset, offset + 5, units('typed')]});
        assert.deepEqual(rows.at(-1).mounts.map(mount => mount.marker), ['strict JSON', 'alternate JSON']);
        replace(alternate);
        observe(state, {configure: 'alternate'});
        observe(retained, {retained: true});
        assert.deepEqual(rows.slice(-1)[0].mounts, rows[1].mounts);
        const valid = [gap, '<div>text</div>'];
        const strictState = EditorState.create({doc: Text.of(valid), extensions: configure(strictBase)});
        const badBase = reject(strictState, strictState.doc.length, strictState.doc.length, '<bad attr="');
        console.log(JSON.stringify({grammar, lines: lines.map(units), rows,
            strictBase: {lines: valid.map(units), ...badBase}}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
