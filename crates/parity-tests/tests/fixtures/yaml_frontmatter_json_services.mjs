// Compare mounted JSON editor services and edits in original source bytes.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const root = mkdtempSync(join(tmpdir(), 'cm-frontmatter-json-services.'));
try {
    const {load} = pinnedModules(process.argv[2], root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {getIndentation, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {insertBracket, closeBrackets} = await load('@codemirror/autocomplete');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {json} = await load('@codemirror/lang-json');
    const header = '---\r\nname: 猫\r\n---\r\n';
    const body = '  {\r      "💡": [\r\n "( x )",\r\n 2\r\n]}';
    const config = {brackets: '()', maxScanDistance: 8};
    const cases = [
        ['default mixed breaks', header + body, null],
        ['explicit separator leaves CR content', header + body, '||'],
        ['unwrapped explicit body', body, '||'],
        ['explicit LF and recovery', header + '{"s": "x\ry",\r\n "n": [\r\n2\r\n}', '\n'],
    ];
    function snapshot(raw, state) {
        const {byteAt} = projectedOffsets(raw);
        const parsed = syntaxTree(state);
        const start = parsed.topNode.lastChild.from;
        const units = state.doc.toString();
        const range = hit => hit ? [byteAt(hit.from), byteAt(hit.to)] : null;
        const brackets = [], quotes = [], indent = [];
        for (const {index, 0: token} of units.matchAll(/[\[\]{}"()]/g)) {
            if (index < start) continue;
            if ('[]{}()'.includes(token)) {
                for (const head of [index, index + 1]) {
                    const hit = matchBrackets(state, head, -1, config)
                        || (head > 0 && matchBrackets(state, head - 1, 1, config))
                        || matchBrackets(state, head, 1, config)
                        || (head < units.length && matchBrackets(state, head + 1, -1, config));
                    brackets.push([byteAt(head), hit ? [range(hit.start), range(hit.end), hit.matched] : null]);
                }
            }
            if ('"('.includes(token)) {
                const head = index + (token === '(' ? 1 : 0);
                const proposal = insertBracket(state.update({selection: {anchor: head}}).state, '"');
                const changes = [];
                if (proposal) proposal.changes.iterChanges((a, b, _c, _d, insert) => {
                    changes.push([byteAt(a), byteAt(b), insert.toString()]);
                });
                quotes.push([byteAt(head), proposal ? [changes, proposal.newSelection.main.head - head] : null]);
            }
        }
        for (let line = state.doc.lineAt(start).number; line <= state.doc.lines; line++) {
            const {from, to} = state.doc.line(line);
            for (const pos of [from, to]) {
                // The native mounted indent service handles the body, not its opening seam.
                if (pos > start) indent.push([byteAt(pos), getIndentation(state, pos)]);
            }
        }
        return {raw, bodyStart: byteAt(start), brackets, quotes, indent};
    }
    for (const [name, raw, separator] of cases) {
        const doc = separator === null ? raw : Text.of(raw.split(/\r?\n/));
        const state = EditorState.create({doc, extensions: [yamlFrontmatter({content: json()}), closeBrackets(),
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        const at = raw.lastIndexOf('2');
        const units = raw.slice(0, at).replace(/\r\n/g, '\n').length;
        const edit = [Buffer.byteLength(raw.slice(0, at)), '123'];
        const updated = state.update({changes: {from: units, to: units + 1, insert: edit[1]}}).state;
        const next = raw.slice(0, at) + edit[1] + raw.slice(at + 1);
        console.log(JSON.stringify({name, separator, config, edit, before: snapshot(raw, state), after: snapshot(next, updated)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
