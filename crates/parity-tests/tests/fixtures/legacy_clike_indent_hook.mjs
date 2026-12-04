// Generate the final four rows of legacy_clike_factory.jsonl with SHA-512-checked pins.
// node crates/parity-tests/tests/fixtures/legacy_clike_indent_hook.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the pinned npm archive directory');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'legacy-clike-indent-hook.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const path = join(dirname(install('@codemirror/legacy-modes').path), 'mode', 'clike.js');
    const {clike} = await import(pathToFileURL(path));
    const {StringStream} = await load('@codemirror/streamparser');
    const [inputs] = readFileSync(new URL('./legacy_clike_factory.jsonl', import.meta.url), 'utf8').split('\n');
    const {afterInputs, triggerInputs} = JSON.parse(inputs);
    const call = scalar => `f("${scalar}x",\tinner(1,\r\nvalue\r\nordinary\r\n)\r\n);`;
    const cases = [
        ['indent hook call before edit', call('β')],
        ['indent hook call after edit', call('🧪')],
        ['indent hook before Allman indentation', 'template leading\n{\n  pending\n}\n"open\nvalue\nclose";', {
            dontIndentStatements: '^template$', keywords: ['template'], allmanIndentation: true, multiLineStrings: true,
        }],
        ['indent hook after type at end of line', 'Kind', {types: ['Kind'], typeFirstDefinitions: true}],
    ];
    function indent(_state, ctx, textAfter, unit) {
        if (textAfter === 'value') {
            return ctx.type === ')' && ctx.align ? ctx.column + unit * 2 : 9;
        }
        if (textAfter === ')' && ctx.type === ')') return 0;
        if (textAfter === '}' && ctx.type === '}') return ctx.indented + unit * 2;
        if (textAfter === '{' && ctx.type === 'top') return ctx.indented + unit + 7;
    }
    for (const [title, source, settings] of cases) {
        const options = {...settings, hooks: 'indent'};
        const mode = clike({
            ...settings,
            keywords: Object.fromEntries((settings?.keywords ?? []).map(word => [word, true])),
            types: Object.fromEntries((settings?.types ?? []).map(word => [word, true])),
            dontIndentStatements: settings?.dontIndentStatements && new RegExp(settings.dontIndentStatements),
            hooks: {indent},
        });
        const state = mode.startState(2);
        const tokens = [], indents = [];
        const width = (text, unit) => {
            const indent = mode.indent(state, text, {unit});
            return indent == null ? null : Math.max(0, indent);
        };
        let offset = 0;
        for (const raw of source.split('\n')) {
            const line = raw.replace(/\r$/, '');
            indents.push(width(line.trimStart(), 2));
            const stream = new StringStream(line, 4, 2);
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = mode.token(stream, state);
                assert.ok(stream.pos > stream.start, title);
                tokens.push([offset + Buffer.byteLength(line.slice(0, stream.start)),
                    offset + Buffer.byteLength(line.slice(0, stream.pos)), style ?? null]);
            }
            offset += Buffer.byteLength(raw) + 1;
        }
        const {autocomplete, commentTokens, indentOnInput} = mode.languageData;
        const lastIndents = afterInputs.map(text => [width(text, 2), width(text, 3)]);
        const trigger = triggerInputs.map(text => indentOnInput.test(text));
        console.log(JSON.stringify({title, options, name: mode.name ?? null, source, tokens, indents, lastIndents,
            commentTokens, trigger, autocomplete, custom: null}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
