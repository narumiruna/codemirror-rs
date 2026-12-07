// node sql_schema_unit.mjs <local npm archives> > sql_schema_unit.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'sql-schema-unit-'));
const units = s => s == null ? null : s.split('').map(c => c.charCodeAt(0));
const emit = value => console.log(JSON.stringify(value));
const now = Date.now;
try {
    const {pins, load} = pinnedModules(archives, scratch, {offline: true});
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const sql = await load('@codemirror/lang-sql');
    const {EditorState, Compartment, Text} = await load('@codemirror/state');
    const {CompletionContext, insertCompletionText, pickedCompletion} = await load('@codemirror/autocomplete');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const javaWithFrontmatter = yamlFrontmatter({content: javaLanguage});
    Date.now = () => 1;
    const spec = {identifierQuotes: '«', caseInsensitiveIdentifiers: true};
    const dialects = {...sql, custom: sql.SQLDialect.define(spec),
        bracket: sql.SQLDialect.define({identifierQuotes: '['}),
        insensitive: sql.SQLDialect.define({caseInsensitiveIdentifiers: true}),
        astral: sql.SQLDialect.define({identifierQuotes: '😀'})};
    const order = ['StandardSQL', 'PostgreSQL', 'MySQL', 'MariaSQL', 'MSSQL', 'SQLite', 'Cassandra', 'PLSQL', 'custom'];
    const high = 'x\ud800', low = 'x\udc00', schemaName = 'S\ud800', tableName = 'T\udc00';
    const column = 'col\ud800', override = 'col\udc00';
    const configs = {
        units: {
            schema: {entries: [
                [high, ['superseded']], [low, ['low']], ['x�', ['replacement']], ['x\ud800\udc00', ['pair']],
                [high, ['id']], ['X\ud800', ['upper']],
                [schemaName, {entries: [[tableName, {self: {label: tableName, type: 'table'}, children: [
                    column, override, {label: override, type: 'field', detail: 'd\udc01', apply: 'v\ud800'}, 'col�',
                ]}]]}],
                [`${schemaName}.p\\.q\ud800.deep\udc00`, ['nested']],
                [`${schemaName}.${tableName}.kid\ud801`, ['child']],
                ['plain', [column]], ["own\udc01", {self: {label: 'shown\udc01'}, children: ['own_child']}],
            ]},
            defaultSchema: schemaName, defaultTable: tableName,
            tables: [{label: tableName, type: 'table override'}, {label: tableName, type: 'table override'}],
            schemas: [{label: schemaName, type: 'schema'}],
        },
        main: {
            schema: {entries: [
                ['10', ['ten']], ['02', ['not an index']], ['2', ['two']],
                ['app.users', {self: {label: 'users', type: 'table', detail: 'table metadata'}, children: [
                    'order number', 'organization', 'Upper', '_under9', '9leading', 'café😀', 'with]quote',
                    {label: 'organization', type: 'column', detail: 'detail 😀', info: 'info',
                        displayLabel: 'organization shown', sortText: 'a', boost: 7, apply: 'mapped_org',
                        section: {name: 'Columns', rank: 2}},
                    {label: '"already"', type: 'column', apply: ''},
                ]}],
                ['app.users.profile', ['timezone']], ['app.roles', ['role_col']],
                ['other.users', ['other_col']], ['app.reports\\.2024', ['report_col']],
                ['app.multi.users', ['multilevel_col']], ['app.empty', []],
                ['app.😀', ['emoji_col']], ['app.�', ['replacement_col']],
                ['"a\nb"', ['multiline_lf']], ['"a\rb"', ['multiline_cr']],
                ['"a\u2028b"', ['multiline_ls']],
            ]},
            defaultSchema: 'app', defaultTable: 'users',
            tables: [{label: 'roles', type: 'table', detail: 'table override'}, {label: 'extra', type: 'table'}],
            schemas: [{label: 'app', type: 'namespace'}, {label: 'users', type: 'shadowed'}],
        },
        plain: {schema: ['Upper', 'lower', 'two words']},
        empty: {schema: []},
        none: {tables: [{label: 'ignored'}]},
        tableOnly: {schema: {entries: [['users', ['col']], ['users.profile', ['timezone']]]}, defaultTable: 'users'},
        first: {schema: ['first']},
        second: {schema: ['second']},
    };
    function namespace(value) {
        if (Array.isArray(value)) return value;
        if (value.self) return {self: value.self, children: namespace(value.children)};
        return Object.fromEntries(value.entries.map(([name, child]) => [name, namespace(child)]));
    }
    function config(key, dialect) {
        const data = configs[key];
        return {...data, schema: data.schema && namespace(data.schema), dialect};
    }
    for (const [name, data] of Object.entries(configs)) {
        // serde_json strings contain Unicode scalars. Carry non-scalar strings as unit arrays in the replay.
        console.log(JSON.stringify({kind: 'config', name, ...data}, (_, v) =>
            typeof v === 'string' && !v.isWellFormed() ? {units: units(v)} : v));
    }
    const separator = EditorState.lineSeparator.of('\r\n');
    function encodeOption(c) {
        return [units(c.label), units(c.type), units(c.apply), units(c.displayLabel), units(c.sortText),
            units(c.detail), units(c.info), c.boost ?? 0, c.section ? [units(c.section.name), c.section.rank] : null];
    }
    const spans = ['', 'az_A9', 'é', '😀', '\ud800', ' x', 'a\n', 'a\r\n', '"x"', '[x]', "'x`", '"', ']', '«x«'];
    emit({kind: 'spans', spans: spans.map(units)});
    const optionLists = new Map();
    function optionsIndex(options) {
        const data = options.map(encodeOption), key = JSON.stringify(data);
        if (!optionLists.has(key)) {
            optionLists.set(key, optionLists.size);
            emit({kind: 'options', options: data});
        }
        return optionLists.get(key);
    }
    function resultAt(source, state, at, explicit) {
        const result = source(new CompletionContext(state, at, explicit));
        return {result, encoded: result && {from: result.from, to: result.to ?? null, filter: result.filter !== false,
            options: optionsIndex(result.options), valid: spans.map(s => result.validFor.test(s))}};
    }
    function query(dialectName, marked, {key = 'main', explicit = false, label, pick, host = 'SQL', lineSeparator = '\r\n'} = {}) {
        const dialect = dialects[dialectName];
        const cfg = config(key, dialect);
        // Exercise real JSON object keys, including escaped isolated surrogates, on both exports.
        const stock = key === 'units' ? {...JSON.parse(JSON.stringify({...cfg, dialect: undefined})), dialect} : cfg;
        const source = sql.schemaCompletionSource(stock);
        const lines = Array.isArray(marked) ? marked : [marked];
        const at = lines.join('\n').indexOf('|');
        assert(at >= 0);
        const text = Text.of(lines.map(s => s.replace('|', '')));
        const grammar = {SQL: dialect, JSON: jsonLanguage, Java: javaLanguage, JavaBody: javaWithFrontmatter, bare: []}[host];
        assert(grammar);
        const state = EditorState.create({doc: text, selection: {anchor: at}, extensions: [
            key === 'units' ? sql.sql(stock) : [grammar, dialect.language.data.of({autocomplete: source})],
            EditorState.lineSeparator.of(lineSeparator),
        ]});
        const {result, encoded} = resultAt(source, state, at, explicit);
        const row = {kind: 'query', label, dialect: dialectName, key, lines: text.toJSON().map(units), at, explicit, result: encoded};
        if (key === 'units') {
            const sources = state.languageDataAt('autocomplete', at, -1);
            assert.equal(sources.length, 2);
            const installed = resultAt(sources[0], state, at, explicit);
            assert.deepEqual(installed.encoded, encoded);
            const shared = r => [...stock.tables, ...stock.schemas].map(item => r?.options.indexOf(item) ?? -1);
            row.shared = shared(result);
            assert.deepEqual(shared(installed.result), row.shared);
        }
        if (host !== 'SQL') {
            row.host = host;
            assert.equal(state.languageDataAt('autocomplete', at, -1).length, 0);
        }
        if (lineSeparator !== '\r\n') row.separator = units(lineSeparator);
        if (pick != null) {
            const option = result.options.find(c => c.label === pick);
            assert(option, `${dialectName} ${marked} ${pick}`);
            const change = state.update({...insertCompletionText(state, option.apply || option.label, result.from, result.to ?? at),
                annotations: pickedCompletion.of(option)});
            row.pick = {option: encodeOption(change.annotation(pickedCompletion)),
                lines: change.newDoc.toJSON().map(units), caret: change.newSelection.main.head,
                event: change.isUserEvent('input.complete')};
        }
        emit(row);
    }
    for (const dialect of order) {
        query(dialect, 'sel|', {label: 'root order and defaults'});
        query(dialect, ['-- 😀\ud800\rhidden', 'select app.users.or|'], {label: 'generated apply', pick: 'order number'});
    }
    for (const [dialect, open, close] of [
        ['StandardSQL', '"', '"'], ['PostgreSQL', '"', '"'], ['MySQL', '`', '`'], ['MariaSQL', '`', '`'],
        ['MSSQL', '[', ']'], ['SQLite', '`', '`'], ['Cassandra', '"', '"'], ['custom', '«', '«'], ['bracket', '[', ']'],
    ]) {
        query(dialect, ['-- 😀\udc00\rhidden', `select app.users.${open}org|${close}`],
            {label: 'typed quoting overrides apply', pick: `${open}organization${close}`});
    }
    query('PLSQL', 'select app.users."org|"', {label: 'string is not a quoted identifier'});
    query('PLSQL', 'select app.users."org|"', {explicit: true, label: 'explicit string fallback'});
    query('StandardSQL', 'select app.users."org|', {pick: '"organization"', label: 'unfinished quote'});
    query('StandardSQL', ['select app.users."org|', 'tail'], {lineSeparator: '"',
        pick: '"organization"', label: 'closing quote check uses the editor separator'});
    query('StandardSQL', 'select app.users.org|', {pick: 'organization', label: 'explicit item apply and metadata'});
    query('StandardSQL', 'select app.users.|', {pick: '"already"', label: 'empty apply uses label'});
    query('StandardSQL', 'select app.users."|"', {label: 'no second quote on already quoted label'});
    query('astral', '|', {key: 'plain', explicit: true, pick: 'two words', label: 'generated quote is one UTF-16 unit'});
    query('bracket', '|', {key: 'plain', explicit: true, pick: 'two words', label: 'generated bracket delimiters'});
    for (const [marked, label] of [
        ['select u.org| from app.users u', 'bare alias'],
        ['select u.org| FROM other.users x JOIN app.users AS u ON x.id = u.id', 'join and AS'],
        ['select u.or|g from app.users u', 'unquoted query ends at caret'],
        ['select u./*skip*/org| from app.users u', 'comment between tokens'],
        ['select U.org| from app.users u', 'alias case stays exact'],
        ['select u.org| from app.users U', 'alias case stays exact (reverse)'],
        ['select U.org| from app.users U', 'uppercase alias'],
        ['select u.org| from app.users u, other.users u', 'last duplicate alias wins'],
        ['select u.org| from other.users v where app.users u', 'end of FROM stops aliases'],
        ['select 1 from app.users u; select u.org|', 'no alias from prior statement'],
        ['select (u.org|) from app.users u', 'grammar statement ancestor'],
        ['select users.org| from other.users users', 'alias overrides schema name'],
        ['select users.profile.time| from other.users users', 'do not expand multipart alias'],
        ['select profile.time|', 'default table fallback'],
        ['select roles.role_col|', 'default schema fallback'],
        ['select Users.org|', 'no schema case folding'],
        ['select app.unknown.org|', 'unknown qualifier declines'],
        ['select app.empty.|', 'known empty level'],
        ['select app."reports.2024".report|', 'escaped namespace dot'],
        ['select app.multi.users.|', 'nested dotted keys'],
        ['select app."😀".|', 'qualified astral name'],
        ['select app."�".|', 'replacement character is a real key'],
        ['select app."\ud800".|', 'lone surrogate is not a replacement character'],
        ['select "\ud800x".org| from app.users as "\ud800x"', 'lossless alias lookup'],
        ['select "\ud800x".org| from app.users as "�x"', 'different aliases stay different'],
        [['select "a', 'b".m|'], 'stored break in a name uses LF'],
        ['select "a\nb".m|', 'literal LF in a name'],
        ['select "a\rb".m|', 'literal CR in a name'],
        ['select "a\u2028b".m|', 'literal Unicode line terminator in a name'],
        ['select "\ud83d|\ude00" from app.users u', 'position inside a pair'],
        ['select 1 from app.users "z", app.users "10", app.users "2", app.users "z" wh|ere 1', 'numeric alias order'],
        ['select app.users.|', 'dangling dot'],
        ['select app.users.)|', 'recovered stray closer'],
        [['select u.org|', 'from app. ( users u; select 9;'], 'alias through a recovered opener'],
        [['select u.|', 'from app. _ users as u; select 9;'], 'alias through two recoveries'],
        ['select u.org| from app. 🦀 users u;', 'alias through recovered supplementary input'],
        ['select u.org|* from app.users u where ([x; y]);', 'alias before recovered semicolon'],
        ['select u.org| from app. ) users u;', 'alias through recovered closer'],
        ['select -- \ud800\rstill hidden|', 'implicit comment decline'],
        ['select |', 'implicit empty decline'],
    ]) query('StandardSQL', marked, {label});
    query('custom', 'select UsErS.or|', {label: 'custom case policy changes apply, not lookup'});
    query('StandardSQL', ['-- 😀\ud800\rhidden', 'select | where x = 1 from app.users as "\udc00"'],
        {explicit: true, pick: '\udc00', label: 'real lossless alias insertion'});
    query('StandardSQL', 'select profile.time|', {key: 'tableOnly', label: 'default table without default schema'});
    query('StandardSQL', '|', {key: 'empty', explicit: true, label: 'empty schema is enabled'});
    query('StandardSQL', '|', {key: 'none', explicit: true, label: 'no schema means no result'});
    query('StandardSQL', ['unparsed', '😀\ud800|'],
        {host: 'bare', explicit: true, label: 'explicit root fallback in a bare state'});
    query('StandardSQL', 'not SQL|', {host: 'bare', label: 'implicit bare query declines'});
    query('bracket', '{"name":"\ud83d|\ude00\ud800"}',
        {host: 'JSON', key: 'plain', explicit: true, label: 'root fallback inside a foreign string'});
    query('bracket', '{"name":"\ud83d|\ude00\ud800"}',
        {host: 'JSON', key: 'plain', label: 'implicit foreign query declines outside an identifier'});
    query('StandardSQL', 'class X { int name = ot|her; }',
        {host: 'Java', key: 'plain', label: 'foreign Identifier uses its node start'});
    query('StandardSQL', 'class X { int name = app.users.or|g; }',
        {host: 'Java', label: 'foreign dotted Identifier uses the schema level'});
    query('StandardSQL', ['---', 'title: 😀', '---', 'class X { int name = app.users.or|g; }'],
        {host: 'JavaBody', label: 'mounted foreign Identifier uses absolute positions'});
    query('StandardSQL', 'class X { int na|me; }',
        {host: 'Java', key: 'plain', label: 'foreign Definition does not act as an Identifier'});
    query('StandardSQL', 'class X { int name; } // fi|eld',
        {host: 'Java', key: 'plain', label: 'implicit foreign comment declines'});
    query('StandardSQL', '|', {host: 'bare', key: 'empty', explicit: true, label: 'bare empty schema result'});
    query('StandardSQL', '|', {host: 'bare', key: 'none', explicit: true, label: 'bare missing schema declines'});

    const parser = new Compartment(), support = new Compartment();
    const dialectAt = name => name === 'JSON' ? jsonLanguage : dialects[name] ?? [];
    const data = (name, key) => {
        const dialect = dialects[name];
        const options = config(key, dialect);
        return options.schema ? dialect.language.data.of({autocomplete: sql.schemaCompletionSource(options)}) : [];
    };
    const keywords = name => dialects[name].language.data.of({autocomplete: sql.keywordCompletionSource(dialects[name])});
    const supportFor = list => list.map(([name, key]) => key === 'keyword' ? keywords(name) : data(name, key));
    {
        const at = 'select u.org'.length;
        let state = EditorState.create({doc: Text.of(['select u.org from app.users u']), selection: {anchor: at},
            extensions: [sql.StandardSQL, data('StandardSQL', 'main'), separator]});
        const source = state.languageDataAt('autocomplete', at, -1)[0];
        const steps = [[undefined, 'initial alias'], ['other.users u', 'change the alias target'],
            ['other.users v', 'change the alias name'], ['app.users AS u', 'restore the alias']];
        for (const [insert, label] of steps) {
            const change = insert && {from: at + ' from '.length, to: state.doc.length, insert};
            if (change) state = state.update({changes: change}).state;
            emit({kind: 'edit', label, at, change, lines: state.doc.toJSON().map(units),
                result: resultAt(source, state, at, false).encoded});
        }
    }
    let state = EditorState.create({doc: Text.of(['']), extensions: [parser.of([]), support.of([]), separator]});
    const retained = [];
    function route(active, sources) {
        state = state.update({effects: [parser.reconfigure(active.map(dialectAt)), support.reconfigure(supportFor(sources))]}).state;
        retained.push(state);
        const inactive = active.length === 0 || active[0] === 'JSON';
        const direct = inactive ? resultAt(sql.schemaCompletionSource(config('first', sql.StandardSQL)), state, 0, true).encoded : undefined;
        emit({kind: 'route', active, sources, seen: seen(state), direct});
    }
    function seen(state) {
        const at = state.selection.main.head;
        return state.languageDataAt('autocomplete', at, -1).map(source => {
            const result = source(new CompletionContext(state, at, true));
            return [result.options.length, units(result.options[0]?.label)];
        });
    }
    route(['StandardSQL'], []);
    route(['StandardSQL'], [['StandardSQL', 'first'], ['StandardSQL', 'none'], ['MySQL', 'second'], ['StandardSQL', 'keyword']]);
    route(['MySQL', 'StandardSQL'], [['StandardSQL', 'first'], ['MySQL', 'second']]);
    route(['JSON', 'StandardSQL'], [['StandardSQL', 'first'], ['MySQL', 'second']]);
    route(['StandardSQL'], [['StandardSQL', 'second'], ['StandardSQL', 'first']]);
    route([], [['StandardSQL', 'second'], ['StandardSQL', 'first']]);
    emit({kind: 'retained', seen: retained.map(seen)});

    for (const [dialect, open, close] of [
        ['StandardSQL', '"', '"'], ['PostgreSQL', '"', '"'], ['Cassandra', '"', '"'], ['MySQL', '`', '`'],
        ['MariaSQL', '`', '`'], ['SQLite', '`', '`'], ['MSSQL', '[', ']'], ['PLSQL', '"', '"'], ['insensitive', '"', '"'],
    ]) {
        const q = s => open + s + close;
        const run = (marked, label, opts = {}) => query(dialect, marked, {key: 'units', label, ...opts});
        run('sel|', 'root defaults and exact equal-label overrides');
        run('select plain.|', 'pick generated column', {pick: column});
        run('select |', 'insert generated namespace', {explicit: true, pick: high});
        if (dialect === 'PLSQL') {
            run(`${q(high)}.|`, 'double quotes are strings, not identifier delimiters');
            continue;
        }
        for (const key of [high, low, 'x�', 'x\ud800\udc00', 'X\ud800', 'x\ud801', 'X\udc00']) {
            run(`${q(key)}.|`, 'distinct table ' + JSON.stringify(units(key)));
        }
        run(`${q(schemaName)}.${q(tableName)}.col|`, 'pick explicit replacement', {pick: override});
        run(`${q(tableName)}.${open}col|${close}`, 'pick quoted replacement through default schema', {pick: q(override)});
        run(`${q(schemaName)}.${q('p.q\ud800')}.${q('deep\udc00')}.|`, 'escaped dot in raw path');
        run(`${q('kid\ud801')}.|`, 'raw child through default table');
        run(`${q('own\udc01')}.|`, 'self option does not rename the child');
        run(`${q('shown\udc01')}.|`, 'self label is not a key');
        run(`select ${q('a\udc00')}.| from ${q(schemaName)}.${q(tableName)} as ${q('a\udc00')}`, 'raw alias to raw table');
        run(`select ${q('a\ud800')}.| from ${q(schemaName)}.${q(tableName)} as ${q('a\udc00')}`, 'wrong alias half');
    }
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
