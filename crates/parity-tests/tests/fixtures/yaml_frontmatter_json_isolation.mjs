// Replay isolation marks from both ordinary mounts in YAML front matter.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-frontmatter-json-isolation.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {bidiIsolates, LanguageSupport} = await load('@codemirror/language');
    const {Direction, EditorView} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const header = '---\r\nname: "אב" # note\r\n---\r\n';
    const body = '{\r\n "عرب": "first",\r\n "key": "last 💡"\r\n}\r\n';
    const cases = [
        ['default RTL lines in both mounts', header + body, false, Direction.LTR, false, false, ['אב', ['عرب','first'], 'last'], 'name'],
        ['unconditional direction overrides', header + body, true, Direction.LTR, true, false, ['note', 'first', 'last'], 'name'],
        ['explicit line policy retains CR on an RTL line', header + '{ "אב": "first",\r "key": "last 💡" }', false, Direction.LTR, false, true, [['אב','last']], 'name'],
        ['default treats the same CR as a line break', header + '{ "אב": "first",\r "key": "last 💡" }', false, Direction.LTR, false, false, [['אב','last']], 'name'],
        ['unwrapped body in an RTL view', body, false, Direction.RTL, true, false, ['عرب', 'last'], 'first'],
        ['remove the header and keep the body', header + body, true, Direction.LTR, false, false, ['first', 'last'], 'header'],
    ];
    for (const [name, source, always, direction, configured, explicit, fragments, edit] of cases) {
        const language = configured ? jsonLanguage.configure({props: [NodeProp.isolate.add({String: 'rtl', PropertyName: 'ltr'})]}) : jsonLanguage;
        const isolation = bidiIsolates({alwaysIsolate: always});
        const [plugin] = isolation;
        let state = EditorState.create({doc: explicit ? Text.of(source.split(/\r?\n/)) : source,
            extensions: [yamlFrontmatter({content: new LanguageSupport(language)}), isolation,
                explicit ? EditorState.lineSeparator.of('\n') : []]});
        function snapshot(raw, state) {
            const {byteAt} = projectedOffsets(raw);
            const text = state.doc.toString();
            const visibleRanges = fragments.map(part => {
                const [start, end] = typeof part === 'string' ? [part, part] : part;
                const from = text.indexOf(start), last = text.indexOf(end, from);
                if (from < 0 || last < 0) throw Error('missing fragment: ' + part);
                return {from, to: last + end.length};
            });
            let value;
            const view = {state, visibleRanges, textDirection: direction, plugin: key => key === plugin ? value : null};
            value = plugin.create(view);
            const marks = state.facet(EditorView.bidiIsolatedRanges)[0](view);
            const ranges = [];
            for (let mark = marks.iter(); mark.value; mark.next()) {
                ranges.push([byteAt(mark.from), byteAt(mark.to), mark.value.spec.attributes.dir]);
            }
            return {source: raw, visible: visibleRanges.map(r => [byteAt(r.from),byteAt(r.to)]), ranges};
        }
        const before = snapshot(source,state);
        const orig = state.doc.toString();
        const from = edit === 'header' ? 0 : orig.indexOf(edit);
        const to = edit === 'header' ? header.replace(/\r\n/g,'\n').length : from + edit.length;
        const insert = edit === 'header' ? '' : '猫' + edit;
        const {byteAt} = projectedOffsets(source);
        const bytes = Buffer.from(source);
        const next = Buffer.concat([bytes.subarray(0,byteAt(from)), Buffer.from(insert), bytes.subarray(byteAt(to))]).toString();
        state = state.update({changes: {from,to,insert}}).state;
        console.log(JSON.stringify({name, always, direction, configured, explicit, before, after: snapshot(next,state), edit: [byteAt(from),byteAt(to),insert]}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
