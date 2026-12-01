// Replay: node crates/legacy-modes/tests/fixtures/rdf_pattern_indent.mjs <archive directory>
// Put a failing curl on PATH to disable the pinned loader's download fallback.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const scratch = mkdtempSync(join(homedir(), '.cache', 'legacy-rdf-indent.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {StringStream} = await load('@codemirror/streamparser');
    const {EditorState} = await load('@codemirror/state');
    const {StreamLanguage, getIndentation, indentUnit} = await load('@codemirror/language');

    const suites = {
        sparql: {
            edit: value => `SELECT * WHERE {\r\n\tBIND(CONCAT("${value}", UCASE(?x,\r\n?y\r\n)), ?label)\r\n}\r\nLIMIT 1`,
            rows: [
                ['square-property-list', 'SELECT * WHERE {\n\t<urn:🧪> [ <urn:pred> <urn:obj> ;\n<urn:next> <urn:obj>\n] .\n}'],
                ['aligned-brace', 'SELECT * WHERE { BIND("🧪" AS ?label) OPTIONAL { ?s ?p ?o .\n?s ?p ?next .\n}\n}'],
                ['pattern-start', 'SELECT * WHERE { "🧪" . ?s\n?p ?o .\n}'],
                ['pattern-realign', 'SELECT * WHERE { <urn:🧪> <urn:predicate> ;\n<urn:next> <urn:obj> .\n}'],
                ['tab-column', 'SELECT * WHERE { BIND(CONCAT("🧪😺",\tUCASE(?x,\n?y\n)), ?label)\n}', 8, 3],
                ['unaligned-comment', '\tSELECT * WHERE { BIND("🧪" AS ?label) OPTIONAL { # comment\n?s ?p ?o .\n}\n}'],
                ['supplementary-after-opener', 'SELECT * WHERE { BIND(CONCAT("🧪",\n?y), ?label)\n}'],
            ],
        },
        turtle: {
            edit: value => `@prefix ex: <https://example.org/> .\r\n\tex:items ("${value}" ("x"\r\n"y"\r\n)) .\r\n# after`,
            rows: [
                ['square-property-list', 'ex:s <urn:🧪> [ ex:pred "value" ;\nex:next "other"\n] .'],
                ['aligned-brace', '{ ex:s ex:p "🧪" . { ex:s ex:p \"x\" .\nex:s ex:p \"y\" .\n}\n}'],
                ['pattern-start', '{ "🧪" . ex:s\nex:p "value" .\n}'],
                ['pattern-realign', '{ <urn:🧪> <urn:predicate> ;\n<urn:next> "value" .\n}'],
                ['tab-column', 'ex:items ("🧪😺"\t("x"\n"y"\n)) .', 8, 3],
                ['unaligned-comment', '\t{ ex:s ex:p "🧪" . { # comment\nex:s ex:p "x" .\n}\n}'],
                ['supplementary-after-opener', 'ex:items ("🧪"\n"y"\n) .'],
            ],
        },
    };
    for (const [name, {edit, rows}] of Object.entries(suites)) {
        const {[name]: mode} = await import(pathToFileURL(join(root, 'mode', `${name}.js`)));
        const language = StreamLanguage.define(mode);
        for (const [id, source, tabSize = 4, unit = 2] of [
            ['edit-bmp', edit('β')],
            ['edit-supplementary', edit('🧪')],
            ...rows,
        ]) {
            const raw = mode.startState(unit);
            const lines = source.split(/(\r\n?|\n)/);
            const indents = [];
            let offset = 0;
            for (let i = 0; i < lines.length; i += 2) {
                const line = lines[i];
                indents.push([offset, mode.indent(raw, line.trimStart(), {unit})]);
                const stream = new StringStream(line, tabSize, unit);
                while (!stream.eol()) {
                    stream.start = stream.pos;
                    mode.token(stream, raw);
                    assert.ok(stream.pos > stream.start && stream.pos <= line.length, `${name} ${id}`);
                }
                offset += Buffer.byteLength(line) + (lines[i + 1]?.length ?? 0);
            }
            const state = EditorState.create({doc: source, extensions: [
                language.extension, EditorState.tabSize.of(tabSize), indentUnit.of(' '.repeat(unit)),
            ]});
            for (let i = 0; i < indents.length; i++) {
                assert.equal(getIndentation(state, state.doc.line(i + 1).from), indents[i][1], `${name} ${id} line ${i + 1}`);
            }
            console.log(JSON.stringify({name, id, source, tabSize, unit, indents}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
