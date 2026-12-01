// node yaml_bracket_props.mjs <archive-root> > yaml_bracket_props.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-yaml-brackets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    const {bracketMatching, bracketMatchingHandle} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const configured = yamlLanguage.configure({props: [
        NodeProp.closedBy.add(type => type.name === '[' ? ['}'] : undefined),
        bracketMatchingHandle.add(type => type.name === '}' ? node => node.parent : undefined),
    ]});
    const base = 'array: ["(😀)", {a: thing}]\r\nother: "(text)"\r\nlast: {hello: 外}';
    for (const [mode, source, extension, afterCursor] of [
        ['stock', base, yamlLanguage, true],
        ['configured', base, configured, true],
        ['before-only', base, configured, false],
        ['frontmatter', '---\r\ntag: {title: "(舟)"}\r\n---\r\n' + base, yamlFrontmatter({content: configured}), true],
        ['markdown', '前\r\n\r\n> ```y\r\n> ' + base.replaceAll('\r\n', '\r\n> ') + '\r\n> ```',
            markdown({codeLanguages: name => name === 'y' ? configured : null}), true],
    ]) {
        let hit;
        const matching = bracketMatching({afterCursor, brackets: '()', renderMatch(value) { hit = value; return []; }});
        const plugin = matching.flat(Infinity).find(value => value instanceof ViewPlugin);
        assert(plugin);
        const state = EditorState.create({doc: source, extensions: [extension, matching]});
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
        console.log(JSON.stringify({mode, source, afterCursor, checks}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
