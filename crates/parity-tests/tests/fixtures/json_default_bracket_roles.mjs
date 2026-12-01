// node json_default_bracket_roles.mjs <SHA-512 archive directory> > json_default_bracket_roles.json
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-default-brackets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {bracketMatching, bracketMatchingHandle} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    const source = '[\r\n  [12],\r\n  {"😀": 0},\r\n  "(終)"\r\n]';
    const {byteAt} = projectedOffsets(source);
    const range = span => span ? [byteAt(span.from), byteAt(span.to)] : null;
    const language = jsonLanguage.configure({props: [
        NodeProp.closedBy.add({Array: ['Object']}),
        NodeProp.openedBy.add({Object: ['Array']}),
        bracketMatchingHandle.add({'Array Object': node => node.firstChild?.nextSibling}),
    ]});
    let result;
    // Use stock caret order, bracket pairs, and distance. Capture the result
    // before rendering so the original start and mate order is preserved.
    const matching = bracketMatching({renderMatch(hit) {
        result = [range(hit.start), range(hit.end), hit.matched];
        return [];
    }});
    const plugin = matching.flat(Infinity).find(extension => extension instanceof ViewPlugin);
    const state = EditorState.create({doc: source, extensions: [language, matching]});
    const probes = [0, source.indexOf('12'), source.indexOf('12') + 1,
        source.indexOf('"😀"'), source.indexOf('"😀"') + '"😀"'.length,
        source.indexOf('('), source.indexOf(')'), source.indexOf('"(終)"') + '"(終)"'.length];
    const hits = probes.map(pos => {
        const head = projectedOffsets(source.slice(0, pos)).units;
        result = null;
        plugin.create({state: state.update({selection: {anchor: head}}).state});
        return [byteAt(head), result];
    });
    console.log(JSON.stringify({source, hits}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
