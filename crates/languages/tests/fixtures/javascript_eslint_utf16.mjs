// node javascript_eslint_utf16.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'eslint-units.'));
const units = str => str.split('').map(unit => unit.charCodeAt(0));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    const js = await load('@codemirror/lang-javascript');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {EditorState, Text} = await load('@codemirror/state');
    const findings = [
        {line: 1, column: 2, endLine: 1, endColumn: 3, severity: 1, message: 'one unit \ud800', ruleId: 'first\udc00', fix: {range: [1, 2], text: '\udc00'}},
        {line: 2, column: 1, endLine: 2, endColumn: 1, severity: 2, message: 'end column one'},
    ];
    const one = {line: 1, column: 1, severity: 2, message: 'initial offset'};
    for (const {name, mode, lines, separator, config, returns} of [
        {name: 'structured lines and surrogate half', mode: 'js', lines: ['😀\ud800;\r', 'second'], separator: ':\ud800', returns: [findings]},
        {name: 'same parser facet in TSX', mode: 'tsx', lines: ['const y: T = <i/>'], config: {}, returns: [[one]]},
        {name: 'mixed script and event mounts with absolute columns', mode: 'html', lines: ['😀<p onclick="run(e)">x</p><script>😀\ud800;', 'beta;</script><style>a {color:red}</style><script type="application/json">{"x":1}</script>'], returns: [[one], findings, [one]]},
        {name: 'empty attached document', mode: 'js', lines: [''], returns: [[one]]},
    ]) {
        const ext = {js: js.javascriptLanguage, tsx: js.tsxLanguage, html: htmlLanguage}[mode];
        const state = EditorState.create({doc: Text.of(lines), extensions: [ext, separator ? EditorState.lineSeparator.of(separator) : []]});
        const calls = [];
        let ruleCalls = 0;
        const verify = js.esLint({
            getRules() { ruleCalls++; return new Map([['yes', {meta: {docs: {recommended: true}}}], ['no', {meta: {docs: {recommended: false}}}]]); },
            verify(text, config) {
                calls.push([units(text), config]);
                assert(returns[calls.length - 1], `${mode}: unexpected region`);
                return returns[calls.length - 1];
            },
        }, config);
        const diagnostics = verify({state});
        assert.equal(calls.length, returns.length);
        const encoded = diagnostics.map(d => {
            const picks = (d.actions || []).map(action => {
                const moved = state.update({changes: {from: 0, insert: '🐾'}}).state;
                const at = d.from + 2;
                let changes;
                action.apply({dispatch(spec) { changes = spec; }}, at, d.to + 2);
                const applied = moved.update(changes);
                return [units(action.name), [changes.changes.from, changes.changes.to, units(changes.changes.insert)], applied.state.doc.toJSON().map(units), applied.scrollIntoView];
            });
            return [d.from, d.to, units(d.message), units(d.source), d.severity, picks];
        });
        const inputs = returns.map(list => list.map(finding => ({...finding, message: units(finding.message), ruleId: finding.ruleId == null ? undefined : units(finding.ruleId),
            fix: finding.fix ? {...finding.fix, text: units(finding.fix.text)} : undefined})));
        console.log(JSON.stringify({name, mode, lines: lines.map(units), separator: separator && units(separator), config, inputs, calls, ruleCalls, diagnostics: encoded}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
