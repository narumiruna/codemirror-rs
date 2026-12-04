// node angular_completion_utf16.mjs <offline npm archives> > angular_completion_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'angular-completion-oracle-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const validity = ['', 'foo', '$x', '\ud800😀', 'x y', '</div', 'a"', "a'", '-', '--a', '/p', 'ret', '😀\r'];
const caret = '\u0001';

try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Check before loading so the shared installer cannot fall back to the network.
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    for (const [name, version] of Object.entries({
        '@codemirror/lang-angular': '0.1.4', '@codemirror/lang-html': '6.4.12',
        '@codemirror/lang-css': '6.3.1', '@codemirror/lang-javascript': '6.2.5',
    })) assert.equal(pins.get(name).version, version);
    const {angular, angularLanguage} = await load('@codemirror/lang-angular');
    const {localCompletionSource} = await load('@codemirror/lang-javascript');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const bundle = angular();

    function query(input, bare = false) {
        let pos, offset = 0;
        const lines = input.map(line => {
            const at = line.indexOf(caret);
            if (at >= 0) {
                assert.equal(pos, undefined);
                pos = offset + at;
                line = line.slice(0, at) + line.slice(at + 1);
                assert(!line.includes(caret));
            }
            offset += line.length + 1;
            return line;
        });
        assert.notEqual(pos, undefined);
        const view = {state: EditorState.create({doc: Text.of(lines), selection: {anchor: pos},
            extensions: [bare ? angularLanguage : bundle, EditorState.lineSeparator.of('|')]}),
            dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 5000));
        const {state} = view, tree = syntaxTree(state);
        function fresh(run) {
            // Start each observation outside the mount, independent of the prior cursor cache.
            tree.resolve(0, 1);
            tree.resolveInner(0, 1);
            return run();
        }
        return {state, pos, lines: lines.map(units), fresh,
            sources: side => fresh(() => state.languageDataAt('autocomplete', pos, side))};
    }

    const [markup] = query([`<div cl${caret}ass="x">body</div>`]).sources(-1);
    const [fixed, local] = query([`<script>ret${caret}</script>`]).sources(-1);
    const [css] = query([`<style>p{display:no${caret}ne}</style>`]).sources(-1);
    assert.equal(local, localCompletionSource);
    const sources = new Map([[markup, 'html'], [fixed, 'fixed'], [local, 'local'], [css, 'css']]);
    assert.equal(sources.size, 4);
    assert(!sources.has(undefined));

    const catalogs = [], keys = new Map();
    function encode(result) {
        if (!result) return null;
        const options = result.options.map(item => [units(item.label), item.type ?? null,
            item.detail == null ? null : units(item.detail),
            typeof item.apply === 'function' ? true : item.apply == null ? null : units(item.apply),
            item.boost ?? null, item.commitCharacters ?? null]);
        const key = JSON.stringify(options);
        if (!keys.has(key)) { keys.set(key, catalogs.length); catalogs.push(options); }
        const valid = result.validFor && new RegExp(`^(?:${result.validFor.source})$`, result.validFor.flags);
        return [result.from, result.to ?? null, keys.get(key), result.filter ?? true,
            result.commitCharacters ?? [], valid ? validity.map(value => valid.test(value)) : null];
    }

    const rows = [];
    for (const [name, input, bare] of [
        ['root markup', [`<${caret}`]],
        ['self-closing tag attributes', [`<Panel cl${caret}ass="x"/>`]],
        ['ordinary attribute value', [`<input type="te${caret}xt">`]],
        ['close tag retains astral units and case', [`<F😀><b /></F${caret}>`]],
        ['between tags', [`<div><p/>${caret}<p/></div>`]],
        ['plain text masks HTML', [`<p>😀\ud800hel${caret}lo</p>`]],
        ['before plain text', [`<p>${caret}hello</p>`]],
        ['after plain text', [`<p>hello${caret}</p>`]],
        ['bound name masks HTML', [`<p [cl${caret}ass]="x"/>`]],
        ['reference masks HTML', [`<p #re${caret}f/>`]],
        ['event name masks HTML', [`<p (cl${caret}ick)="run()"/>`]],
        ['directive name masks HTML', [`<p *ng${caret}For="items"/>`]],
        ['bound value start', [`<p [class]="${caret}ret"/>`]],
        ['bound value end', [`<p [class]="ret${caret}"/>`]],
        ['empty bound value', [`<p [class]="${caret}"/>`]],
        ['ordinary attribute content inside replacement', [`<p title="pre${caret}fix {{ret}}"/>`]],
        ['ordinary attribute interpolation', [`<p title="prefix {{ ret${caret} }}"/>`]],
        ['interpolation opener', [`<p>{{${caret}x}}</p>`]],
        ['interpolation empty', [`<p>{{${caret}}}</p>`]],
        ['interpolation identifier after raw units', [`<p>😀\ud800{{ ret${caret} }}</p>`]],
        ['interpolation end', [`<p>{{ret${caret}}}</p>`]],
        ['after interpolation', [`<p>{{ret}}${caret}</p>`]],
        ['interpolation member suppression', [`<p>{{ user.na${caret}me }}</p>`]],
        ['interpolation after optional chain', [`<p>{{ user?.${caret}name }}</p>`]],
        ['interpolation with no prefix', [`<p>{{ [1, ${caret} 2] }}</p>`]],
        ['single-quoted bound value', [`<p [class]='va${caret}lue'/>`]],
        ['bound string suppression', [`<p [class]="'a${caret}b'"/>`]],
        ['expression local scopes', ['<script>const componentOnly = 0;</script>', '<p>😀\ud800{{ ((outer) => {',
            '  const value𐐀 = 1;', '  let render = (inner) => {', `    return va${caret}lue𐐀 + outer + inner;`,
            '  };', '  return render;', '})(1) }}</p>']],
        ['event statement scopes', ['<p (click)="/*😀\udc00\r*/ const top = 1;',
            `  function run(arg) { let inner = 0; re${caret}turn inner; let later = 2; } run(top);"/>`]],
        ['directive statement scopes and duplicates', [`<p *ngIf="var item = 1; var item = 2; outer${caret}; var later = 0"/>`]],
        ['event definition suppression', [`<p (click)="let va${caret}lue = 1;"/>`]],
        ['event comment suppression', [`<p (click)="/* re${caret}t */ go()"/>`]],
        ['event scope excludes other mounts', [`<p (blur)="let other = 0" (click)="let value = 1; va${caret}lue"/>`]],
        ['event caret inside astral identifier', [`<p (click)="let value𐐀 = 1; value\ud801${caret}\udc00"/>`]],
        ['event empty', [`<p (click)="${caret}"/>`]],
        ['script scope and UTF-16', ['<Panel/>', '<script>/*😀\udc00\r*/',
            'const value𐐀 = 1;', `function render(arg) { return va${caret}lue𐐀 + arg; }</script>`]],
        ['TypeScript mount has JS catalog', [`<script lang="ts">const value: T = thing; val${caret}ue;</script>`]],
        ['TSX mount suppresses in JSX text', [`<script type="text/typescript-jsx">const el: T = <div>he${caret}llo</div>;</script>`]],
        ['importmap expression', [`<script type="importmap">{"imports": {"a": ret${caret}}}</script>`]],
        ['script start', [`<script>${caret}ret</script>`]],
        ['script start with Angular opener replacement', [`<script [x]="y">${caret}ret</script>`]],
        ['script end', [`<script>ret${caret}</script>`]],
        ['empty script', [`<script>${caret}</script>`]],
        ['script type ignored', [`<script type="text/plain">ret${caret}</script>`]],
        ['ordinary event attribute', [`<p onclick="let value = 1; va${caret}lue"/>`]],
        ['style value', [`<style>p { display: no${caret}ne }</style>`]],
        ['style variable', ['<style>/*😀\ud800*/', `p { --tone: red; color: var(--to${caret}ne) }</style>`]],
        ['style property without DOM options', [`<style>p { dis${caret}play: block }</style>`]],
        ['style start', [`<style>${caret}p { display: none }</style>`]],
        ['style end', [`<style>p { display: none }${caret}</style>`]],
        ['style start with Angular opener replacement', [`<style [media]="q">${caret}p{display:none}</style>`]],
        ['quoted style', [`<p style="display: no${caret}ne"/>`]],
        ['quoted style start', [`<p style="${caret}display: none"/>`]],
        ['quoted style end', [`<p style="display: none${caret}"/>`]],
        ['unquoted style', [`<p style=display:no${caret}ne />`]],
        ['interpolated style replaces CSS overlay', [`<p style="display: no${caret}ne; color: {{tone}}"/>`]],
        ['interpolated style selects JS', [`<p style="color: {{ to${caret}ne }}"/>`]],
        ['second interpolation in one attribute has its own scope', [`<p title="{{(first) => first}} {{(second) => se${caret}cond}}"/>`]],
        ['interpolated event attribute replaces script overlay', [`<p onclick="go(${caret}); {{more}}"/>`]],
        ['style lang ignored', [`<style lang="scss">p { display: no${caret}ne }</style>`]],
        ['bare markup', [`<p cl${caret}ass="x"/>`], true],
        ['bare expression', [`<p>{{ ret${caret} }}</p>`], true],
        ['bare statement', [`<p (click)="let value = 1; va${caret}lue"/>`], true],
        ['bare script', [`<script>ret${caret}</script>`], true],
        ['bare style', [`<style>p { display: no${caret}ne }</style>`], true],
    ]) {
        const {state, pos, lines, fresh, sources: at} = query(input, bare);
        const ids = side => at(side).map(source => {
            assert(sources.has(source), `unknown source in ${name}`);
            return sources.get(source);
        });
        const results = at(-1).map(source => [false, true].map(explicit => fresh(() =>
            encode(source(new CompletionContext(state, pos, explicit))))));
        rows.push({name, lines, pos, bare: !!bare, sides: [-1, 1].map(ids), results});
    }
    console.log(JSON.stringify({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), validity: validity.map(units), catalogs}));
    for (const row of rows) console.log(JSON.stringify(row));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
