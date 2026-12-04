// Replay: node yaml_frontmatter_xml_brackets.mjs <offline SHA-512 archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the local npm archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'yaml-frontmatter-xml-brackets-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {bracketMatching, bracketMatchingHandle} = await load('@codemirror/language');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    const configured = xmlLanguage.configure({props: [bracketMatchingHandle.add({
        OpenTag: node => node.getChild('Attribute')?.getChild('AttributeName') ?? node.getChild('TagName'),
        CloseTag: node => node.firstChild,
    })]});
    const wrap = content => yamlFrontmatter({content});
    const initial = '---\r\nheader: [鳥😀]\r\n---\r\n<root attr="(魚😀)">\r\n  <leaf/>(\r\n  )\r\n</root>';
    const slot = new Compartment();
    const options = new Compartment();
    let hit;
    const matching = afterCursor => bracketMatching({afterCursor, renderMatch(value) { hit = value; return []; }});
    const state = EditorState.create({doc: initial, extensions: [slot.of(wrap(xmlLanguage)), options.of(matching(true))]});
    function capture(step, state, source, edit = null) {
        const plugin = options.get(state).flat(Infinity).find(value => value instanceof ViewPlugin);
        assert(plugin);
        const {byteAt} = projectedOffsets(source);
        const range = r => r ? [byteAt(r.from), byteAt(r.to)] : null;
        const checks = [];
        let pos = 0;
        for (const part of ['', ...source.match(/\r\n|[^]/gu)]) {
            pos += part === '\r\n' ? 1 : part.length;
            hit = null;
            plugin.create({state: state.update({selection: {anchor: pos}}).state});
            checks.push([byteAt(pos), hit ? [range(hit.start), range(hit.end), hit.matched] : null]);
        }
        console.log(JSON.stringify({step, source, edit, checks}));
    }
    function insert(step, run, source, pos, text) {
        const tx = run.update({changes: {from: pos, insert: text}});
        const next = projectInput(source, tx);
        capture(step, tx.state, next, [projectedOffsets(source).byteAt(pos), text]);
        return [tx.state, next];
    }
    capture('stock', state, initial);
    const custom = state.update({effects: slot.reconfigure(wrap(configured))}).state;
    capture('configured', custom, initial);
    const [shifted, shiftedSource] = insert('header-edit', custom, initial,
        custom.doc.toString().indexOf('鳥'), '雪🐙');
    const [edited, editedSource] = insert('body-edit', shifted, shiftedSource,
        shifted.doc.toString().indexOf('魚'), '外');
    capture('before-only', edited.update({effects: options.reconfigure(matching(false))}).state, editedSource);
    capture('retained', state, initial);
    const empty = initial.slice(0, initial.indexOf('<root'));
    capture('empty-body', EditorState.create({doc: empty,
        extensions: [slot.of(wrap(xmlLanguage)), options.of(matching(true))]}), empty);
    const body = initial.slice(empty.length);
    capture('no-header', EditorState.create({doc: body,
        extensions: [slot.of(wrap(xmlLanguage)), options.of(matching(true))]}), body);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
