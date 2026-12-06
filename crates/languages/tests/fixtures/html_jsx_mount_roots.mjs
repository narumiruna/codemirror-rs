// node html_jsx_mount_roots.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const root = mkdtempSync(join(tmpdir(), 'html-jsx-mount-roots-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const sides = [-3, -2, -1, -0.5, '-0', 0, 0.5, 1, 2, 3, 4, 'NaN', '-Infinity', 'Infinity'];
    const jsx = '<script type="text/babel">const v = <One x="😀">text</One>;</script>';
    const tsx = '<script type="text/typescript-jsx">const v: T = <One x="😀" />;</script>';
    const sheet = '<style>h1{color:red}</style>';
    const attr = '<b style="display:block" onclick="go()">😀</b>';
    const cases = [
        ['single JSX mount', jsx], ['single TSX mount', tsx],
        ['long JSX text spans the rebased lookup', '<script type="text/babel">const v = <One>' + 'word '.repeat(28) + '</One>;</script>'],
        ['script then stylesheet', jsx + sheet], ['stylesheet then script', sheet + jsx],
        ['mixed attribute, JSX, TSX, and stylesheet mounts', attr + jsx + tsx + sheet],
        ['explicit text before JSX', ' '.repeat(1024) + jsx + sheet],
        ['lone surrogate in JSX text', '<script type="text/jsx">(<p>\ud800</p>)</script>' + sheet],
    ];
    const shallow = '<script type="text/jsx">(<X a="one"/>);</script>';
    const deep = '<script type="text/jsx">let x = <Y>{name}</Y>; console.log(<Z/>);</script>';
    cases.push(
        ['climb past the first script', shallow + jsx + sheet],
        ['climb into an earlier JSX script', jsx + deep + sheet],
        ['body ends before the rebased probe', deep + jsx + sheet],
        ['packed opener and stylesheet blockers', '<section><b></b><span>x</span></section>' + jsx + sheet + deep],
    );
    const data = [htmlLanguage.data.of({probe: 'H'}), cssLanguage.data.of({probe: 'C'}),
        javascriptLanguage.data.of({probe: 'J'})];
    const comment = rows => rows[0]?.block?.open === '{/*' ? 'X' : rows[0]?.block?.open === '<!--' ? 'H' :
        rows[0]?.block?.open === '/*' ? 'B' : '-';
    // Check final syntax rather than the initial state's wall-clock parse budget.
    Date.now = () => 1;
    for (const [name, doc] of cases) {
        const state = EditorState.create({doc, extensions: [htmlLanguage, data]});
        const strict = EditorState.create({doc, extensions: [htmlLanguage.configure({strict: true}), data]});
        assert.equal(syntaxTree(state).length, doc.length, name);
        let last = '';
        const runs = [];
        for (let at = 0; at <= doc.length + 1; at++) {
            const row = sides.map(side => {
                const selector = Number(side);
                const scope = state.languageDataAt('probe', at, selector)[0];
                const value = scope + comment(state.languageDataAt('commentTokens', at, selector));
                assert.equal(
                    strict.languageDataAt('probe', at, selector)[0] + comment(strict.languageDataAt('commentTokens', at, selector)),
                    value,
                    `${name}: default vs strict at ${at} side ${side}`,
                );
                return value;
            }).join('');
            assert.equal(row.length, sides.length * 2, name);
            if (row !== last) runs.push([at, row]);
            last = row;
        }
        console.log(JSON.stringify({name, units: doc.split('').map(ch => ch.charCodeAt(0)), sides, runs}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
