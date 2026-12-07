// Capture: node crates/legacy-modes/tests/fixtures/legacy_edit_matrix.mjs <pinned archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, readdirSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const root = mkdtempSync(join(tmpdir(), 'legacy-edit-matrix.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const dir = join(dirname(install('@codemirror/legacy-modes').path), 'mode');
    const {EditorState, Text} = await load('@codemirror/state');
    const {StreamLanguage, getIndentation, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {getStyleTags} = await load('@lezer/highlight');
    const {StringStream} = await load('@codemirror/streamparser');
    const bundledSource = 'first\n/*🧪\n*/\n\tx\n*/';
    function snapshot(state) {
        const spans = [], indents = [];
        syntaxTree(state).iterate({enter(node) {
            const tags = getStyleTags(node)?.tags;
            if (tags?.length) spans.push([node.from, node.to, tags.map(t => [t.name, ...t.modified.map(m => m.name)].join('.'))]);
        }});
        for (let n = 1; n <= state.doc.lines; n++) indents.push(getIndentation(state, state.doc.line(n).from));
        return {spans, indents};
    }
    function rawTokens(mode, source) {
        const tokens = [], state = mode.startState?.(3) ?? true;
        let offset = 0;
        for (const line of typeof source === 'string' ? source.split('\n') : source) {
            const stream = new StringStream(line, 8, 3);
            if (!line) mode.blankLine?.(state, 3);
            let idle = 0;
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = mode.token(stream, state) ?? null;
                if (stream.pos === stream.start) {
                    assert.ok(++idle < 10);
                    continue;
                }
                idle = 0;
                assert.ok(stream.start < stream.pos && stream.pos <= line.length);
                tokens.push([offset + stream.start, offset + stream.pos, style]);
            }
            offset += line.length + 1;
        }
        return tokens;
    }
    function replay(key, mode, source, remove, insert, titles) {
        const at = source.indexOf(remove);
        assert.ok(at >= 0);
        const state = EditorState.create({doc: source, extensions: [StreamLanguage.define(mode).extension,
            EditorState.tabSize.of(8), indentUnit.of('   ')]});
        const before = snapshot(state);
        const changed = state.update({changes: {from: at, to: at + remove.length, insert}}).state;
        const after = snapshot(changed);
        if (titles) {
            for (const [view, doc, expected] of [[before, state.doc, titles[0]], [after, changed.doc, titles[1]]]) {
                const title = doc.toString().indexOf('title=');
                assert.equal(view.spans.some(([from, to, tags]) => from === title && to === title + 5 && tags.includes('attributeName')), expected, key.pug);
            }
        }
        assert.deepEqual(snapshot(changed.update({changes: {from: at, to: at + insert.length, insert: remove}}).state), before);
        const raw = key.module || key.promotionGate ? [rawTokens(mode, source), rawTokens(mode, changed.doc.toString())] : undefined;
        console.log(JSON.stringify({...key, source, remove, insert, before, after, raw}));
    }
    let count = 0;
    const otherExports = [], unitSweep = [];
    for (const file of readdirSync(dir).filter(f => f.endsWith('.js')).sort()) {
        for (const [name, mode] of Object.entries(await import(pathToFileURL(join(dir, file))))) {
            if (typeof mode.token !== 'function') {
                otherExports.push(`${file}:${name}`);
                if (name === 'keywords') assert.deepEqual(mode, JSON.parse(readFileSync(new URL(
                    '../../../parity-tests/tests/fixtures/legacy_style_keywords.json', import.meta.url))));
                continue;
            }
            replay({module: file.slice(0, -3), name}, mode, bundledSource, '*/', '');
            unitSweep.push([file.slice(0, -3), name, ['🧪x', '"🧪"', '\t🧪x=1', 'end'], 0, 1, 'a']);
            unitSweep.push([file.slice(0, -3), name, ['head(', '\t"ab', 'cd")', 'tail', 'end'], 1, 3, '"']);
            count++;
        }
    }
    assert.equal(count, 144);
    assert.deepEqual(otherExports.sort(), ['asn1.js:asn1', 'clike.js:clike', 'css.js:keywords', 'css.js:mkCSS',
        'python.js:mkPython', 'simple-mode.js:simpleMode', 'sql.js:sql', 'xml.js:mkXML']);

    // Do not serialize malformed UTF-16 as JSON strings. Keep every raw token
    // boundary, including boundaries at which the two halves have different styles.
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    for (const [module, name, lines, line, column, replacement] of [
        ...unitSweep,
        ['clojure','clojure',['\\\ud800 end'],0,1,'🧪'],
        ['rust','rust',["let x = '\ud800';"],0,9,'🧪'],
        ['clike','scala',["'\ud800'"],0,1,'🧪'],
        ['textile','textile',['p(\ud800). head'],0,2,'🧪'],
        ['xml','xml',['<\ud800a',' attr="ok">','</\ud800a>'],0,1,'🧪'],
        ['cmake', 'cmake', ['🧪build(x)', 'next()'], 0, 1, ''],
        ['shell', 'shell', ['🧪foo=1', 'echo $foo'], 0, 0, ''],
        ['brainfuck', 'brainfuck', ['+🧪>', '+.'], 0, 1, '+'],
        ['verilog', 'tlv', ['\\\\TLV', '   🧪', '   /scope'], 1, 4, 'a'],
        ['haskell', 'haskell', ["'🧪'", "'x'"], 0, 1, ''],
        ['wast', 'wast', ['v128🧪load', '(module)'], 0, 4, ''],
        ['shell', 'shell', ['cat <<🧪', '\ue000', '\ud83e', '🧪', 'echo done'], 3, 0, '\ue000'],
        ['cmake', 'cmake', ['\ue000\ud800build(x)', '\udc00run()'], 0, 1, '\ue001'],
        ['pug', 'pug', ['p(data=(𐐀)', '  title=label)'], 0, 9, ''],
        ['pug', 'pug', ['p(data=(🧪)', '  title=label)'], 0, 8, 'a'],
        ['pug', 'pug', ['p(data=(𐐀)', '  title=label)', '| \ue001'], 2, 2, '\ue000'],
        ['pug', 'pug', ['p(data=("\ud800")', '  title=label)'], 0, 9, '\udfff'],
        ['cmake', 'cmake', ['x(\r\n🧪build(x)', 'end()'], 0, 5, '\n'],
        ['cmake', 'cmake', ['foo()', '\n', '\ud800build(x)'], 2, 0, '\ue000'],
    ]) {
        const parser = (await import(pathToFileURL(join(dir, `${module}.js`))))[name];
        const init = () => EditorState.create({doc: Text.of(lines), extensions: [StreamLanguage.define(parser),
            EditorState.tabSize.of(8), indentUnit.of('   ')]});
        if (module === 'yacas' && lines[0] === '🧪x') {
            assert.throws(init, /Stream parser failed to advance stream/);
            const stream = new StringStream(lines[0],8,3), state = parser.startState(3);
            const attempts = Array.from({length:10}, () => [parser.token(stream,state), stream.pos]);
            assert.ok(attempts.every(([style,pos]) => style === 'error' && pos === 0));
            console.log(JSON.stringify({stall: 'yacas', lines: lines.map(units), attempts, error: 'Stream parser failed to advance stream.'}));
            continue;
        }
        const state = init();
        const at = state.doc.line(line + 1).from + column;
        const edited = state.update({changes: {from: at, to: at + 1, insert: replacement}}).state;
        console.log(JSON.stringify({unitMode: [module, name], lines: lines.map(units), line, column,
            before: snapshot(state), after: snapshot(edited), insertUnits: units(replacement), raw: [rawTokens(parser, lines), rawTokens(parser, edited.doc.toJSON())]}));
    }

    const mode = async (module, name) => (await import(pathToFileURL(join(dir, `${module}.js`))))[name];
    for (const [module, name, close] of [
        ['crystal','crystal','end'], ['julia','julia','end'], ['lua','lua','end'], ['oz','oz','end'],
        ['vb','vb','end'], ['vbscript','vbScript','end'], ['vbscript','vbScriptASP','end'], ['yacas','yacas','];'],
    ]) replay({signedMode: [module,name]}, await mode(module,name), `x\n${close}`, close, 'x');
    for (const [module, name, close] of [
        ['nginx','nginx','}'], ['smalltalk','smalltalk',']'], ['dtd','dtd',']'],
        ['python','python','else:'], ['python','cython','finally:'],
    ]) replay({signedAudit: [module,name]}, await mode(module,name), `x\n${close}`, close, 'x');
    replay({factoryCase:'python-root-indent'}, (await mode('python','mkPython'))({hangingIndent:5}), 'x\nelse:', 'else:', 'x');
    replay({renderMode:['cmake','cmake']}, await mode('cmake','cmake'), '# 🧪\nβbuild(x)\nnext()', 'β', '🧪');
    const ceylon = await mode('clike', 'ceylon');
    const safe = EditorState.create({doc:'x\n#a', extensions:[StreamLanguage.define(ceylon)]});
    assert.throws(() => safe.update({changes:{from:3,to:4,insert:'g'}}).state, /Stream parser failed to advance stream/);
    const stream = new StringStream('#g',8,3), st = ceylon.startState(3);
    const attempts = Array.from({length:10}, () => [ceylon.token(stream,st), stream.pos]);
    assert.ok(attempts.every(([style,pos]) => style === 'number' && pos === 0));
    console.log(JSON.stringify({stall:'ceylon', lines:['x','#g'].map(units), attempts}));
    const first = {first: true};
    for (const [module, factory, config, source, remove, insert] of [
        ['asn1', 'asn1', {keywords: {first: true, 'βfirst': true, '🧪first': true}}, 'first\nβfirst\n"🧪"\nfirst', 'β', '🧪'],
        ['clike', 'clike', {keywords: first}, bundledSource, '*/', ''],
        ['css', 'mkCSS', {inline: true, propertyKeywords: first}, 'first: /*🧪*/\nred;\nfirst: red', '*/', ''],
        ['python', 'mkPython', {extra_keywords: ['first'], hangingIndent: 5}, 'first\nf("🧪", g(\nx\n))', 'g(', 'g(y,'],
        ['sql', 'sql', {keywords: first}, 'first\n/*🧪*/\nfirst', '*/', ''],
        ['xml', 'mkXML', {allowMissing: true, multilineTagIndentFactor: 2, multilineTagIndentPastTag: false}, '<root>\n🧪<child\n flag>\n</root>', 'child', 'child>'],
        ['simple-mode', 'simpleMode', {start: [{regex: /first/, token: 'atom', indent: true}, {regex: /end/, token: 'keyword', dedent: true}]}, 'first\n🧪\nfirst\nend', 'first', 'other'],
    ]) replay({factory, factoryModule: module}, (await mode(module, factory))(config), source, remove, insert);

    replay({factoryCase:'simple-mode-patterns'}, (await mode('simple-mode','simpleMode'))({start:[
        {regex:/\x!/,token:'atom'}, {regex:/\w\b/iu,token:'keyword'},
        {regex:/(?:(?<unit>β)|(?<unit>🧪))\k<unit>/, token:'number'},
    ]}), 'x!\nK\nββ', 'ββ','🧪🧪');
    const halves = (await mode('simple-mode', 'simpleMode'))({start: [
        {regex: /(?=(?<head>.))..!/, token: match => match.groups.head.charCodeAt(0) === 0xd83e ? 'atom' : 'number'},
        {regex: /.?(?<tail>.)\?/, token: match => match[1].charCodeAt(0) === 0xddea ? 'keyword' : 'string'},
    ]});
    replay({factoryCase: 'capture-units'}, halves, '🧪!\n🧪?\nAB!', '🧪!', '😀!');

    const clike = await mode('clike','clike');
    replay({factoryCase:'clike-hooks'}, clike({
        keywords: w => w === '🧪x', isReservedIdentifier: w => w === '__r',
        hooks: {
            '@'(s) { s.eat('!'); return false; },
            token(s, state, style) { if (s.current() === '@!abc' && style === 'variable') return 'atom'; },
            indent(state, ctx, after, unit) { if (after === '__r') return unit + ctx.column; },
        },
    }), '🧪x(@!abc)\n__r', '@!', '@');
    replay({factoryCase:'css-hook'}, (await mode('css','mkCSS'))({inline:true, tokenHooks:{
        '%'(s) { s.eat('!'); return false; },
    }}), 'color: %!red;\ncolor: blue;', '%!', '%');
    replay({factoryCase:'sql-hook'}, (await mode('sql','sql'))({hooks:{
        '@'(s) { return s.match('🧪') ? 'atom' : false; }
    }}), 'select @🧪\nfrom x', '🧪', 'β');
    const cssState = (await mode('css','mkCSS'))({tokenHooks:{
        '%'(s,st) {
            s.skipToEnd();
            st.inValue = st.context.type === 'prop';
            st.tokenize = (s,st) => {
                s.skipToEnd();
                if (s.current() === 'stop') st.tokenize = null;
                return [st.inValue ? 'string' : 'number','comment'];
            };
            return [st.inValue ? 'atom' : 'keyword','comment'];
        }
    }});
    const sqlState = (await mode('sql','sql'))({hooks:{
        '@'(s,st) {
            s.skipToEnd();
            st.paren = st.context?.type === ')';
            const base = st.tokenize;
            st.tokenize = (s,st) => {
                s.skipToEnd();
                if (s.current() === 'stop') st.tokenize = base;
                return st.paren ? 'string' : 'number';
            };
            return st.paren ? 'atom' : 'keyword';
        }
    }});
    for (const [name,parser,source,old,next] of [
        ['css',cssState,'body {\ncolor:\n%open\n  body\nstop\n;\n}',':',';'],
        ['sql',sqlState,'select (\n@open\n  body\nstop\n)\nend','(','['],
    ]) {
        replay({factoryCase:`${name}-state`}, parser, source, old, next);
        replay({factoryCase:`${name}-resume`}, parser, source, 'stop', 'more');
    }
    // Both calls on the second line see identical stream input. The JS hook
    // can distinguish them using the parser state, not the current line.
    replay({factoryCase:'clike-state-hook'}, clike({keywords:{key:true},hooks:{
        token(s, state) { if (s.current() === 'x') return state.prevToken === 'keyword' ? 'atom' : 'number'; }
    }}), 'key\nx', 'key', 'other');

    // Dense input must not change the scanner's unit width or alphabet.
    const allPrivate = Array.from({length:0xf900-0xe000}, (_,i)=>String.fromCharCode(0xe000+i)).join('');
    const alphabet = EditorState.create({doc:'+' + allPrivate,extensions:[StreamLanguage.define(await mode('diff','diff'))]});
    const half = alphabet.update({changes:{from:1,insert:'\ud800'}}).state;
    assert.deepEqual(snapshot(half).spans, [[0,6402,['inserted']]]);
    console.log(JSON.stringify({promotionLimit:'unit-alphabet', before:snapshot(alphabet), after:snapshot(half)}));
    const allSurrogates = Array.from({length:2048}, (_,i)=>String.fromCharCode(0xd800+i)).join('');
    const dense = EditorState.create({doc:allPrivate+allSurrogates.repeat(2),extensions:[StreamLanguage.define(await mode('brainfuck','brainfuck'))]});
    const changedDense = dense.update({changes:{from:0,to:1,insert:'+'}}).state;
    console.log(JSON.stringify({promotionLimit:'dense-line-cutoff',before:snapshot(dense),after:snapshot(changedDense)}));
    const splitHook = clike({isIdentifierChar:/[a-z]/,hooks:{token(s,st) {
        if (s.current() === 'x') { s.next(); return 'atom'; }
        if (st.prevToken === 'atom') return 'number';
    }}});
    assert.deepEqual(rawTokens(splitHook,'x🧪'), [[0,2,'atom'],[2,3,'number']]);
    replay({promotionGate:'clike-unit-hook'}, splitHook, 'seed;\nxβ', 'β', '🧪');
    const joinedHook = clike({isIdentifierChar:/[a-z]/,hooks:{token(s,st) {
        if (s.current() === 'x') return s.next() === '\ud83e' ? 'atom' : 'number';
        if (s.current() === '\uddea' && st.prevToken === 'atom') return 'atom';
        if (s.current() === 'y') return st.prevToken === 'atom' ? 'keyword' : 'string';
    }}});
    replay({promotionGate:'clike-joined-hook'}, joinedHook, 'xβ y', 'β', '🧪');
    replay({promotionGate:'python-word-regexp'}, (await mode('python','mkPython'))({extra_keywords:['do+']}), 'x\ndoo', 'doo','dog');
    const py = await mode('python','mkPython');
    replay({promotionGate:'python-word-groups'},py({extra_keywords:[String.raw`(go)\30`],extra_builtins:['f(?=oo)','n[0-9]+']}), 'gogo n12 n12x', 'n12 ', 'n7 ');
    replay({promotionGate:'python-word-units'},py({extra_keywords:[String.raw`a\uD83E\uDDEA(?=x)`]}), 'a🧪x', 'a','z');
    const pug = await mode('pug', 'pug');
    const escaped = String.raw`\u0061`;
    const label = escaped.repeat(8);
    replay({pug:'contiguous-escapes'}, pug, `p(data=(function(){${label}: {}})\n  title=label)`, label, label+escaped, [true,true]);
    // Independent sibling labels are valid at both sizes.
    const sibling = `${escaped}: {} `;
    replay({promotionGate:'pug-label-limit'}, pug, `p(data=(function(){${sibling.repeat(8)}})\n  title=label)`, sibling.repeat(8),sibling.repeat(9),[true,true]);
    for (const [name, expr, remove, insert, after] of [
        ['regexp-reversed-range', '/[a-z]/', 'a-z', 'z-a', false],
        ['regexp-missing-group', '/(x)/', '(x)', '(x', false],
        ['regexp-quantifier', '/a{1,3}/', '1,3', '3,1', false],
        ['regexp-backreference', String.raw`/(?<a>x)\k<a>/u`, '<a>/', '<b>/', false],
        ['regexp-legacy-identity', String.raw`/\x/`, '/\\x/', String.raw`/\x/u`, false],
        ['regexp-quoted-text', '"/[a-z]/"', 'a-z', 'z-a', true],
        ['function-rest', 'function(a,...r){}', '...r', '...r, b', false],
        ['rest-comma', 'function(...r/*ok*/){}', '/*ok*/', '/*ok*/,', false],
        ['rest-default', '(...r)=>r', '...r', '...r=1', false],
        ['array-pattern', 'function([a,...r]){}', '...r', '...r,b', false],
        ['object-pattern', 'function({a,...r}){}', '...r', '...r,b', false],
        ['object-rest-default', 'function({a,...r}){}', '...r', '...r=1', false],
        ['object-rest-pattern', 'function({a,...r}){}', '...r', '...{x}', false],
        ['assignment-pattern', 'function(){ [a,...r]=items; }', '...r', '...r,', false],
        ['rest-pattern-default', 'function(...[a=1]){}', 'a=1', 'a=1,b=2', true],
        ['call-spread', 'f(...r)', '...r', '...r, b', true],
        ['object-spread', '{...r}', '...r', '...r, b', true],
        ['array-spread', '[...r]', '...r', '...r, b', true],
        ['switch-default', 'function(){ switch(x){ default: case 1: } }', 'case 1', 'default', false],
        ['nested-switch', 'function(){ switch(x){ default: switch(y){ case 1: } } }', 'case 1', 'default', true],
        ['duplicate-arrow-param', '(x,y)=>x', ',y', ',x', false],
        ['duplicate-default-param', 'function(x,y=1){}', ',y', ',x', false],
        ['duplicate-rest-param', 'function(x,...y){}', '...y', '...x', false],
        ['duplicate-pattern-param', 'function([x],{y}){}', '{y}', '{x}', false],
        ['renamed-pattern-param', 'function({x:y},z){}', ',z', ',y', false],
        ['computed-pattern-param', 'function({[x]:y},z){}', ',z', ',x', true],
        ['var-let', 'function(){var x; let y;}', 'let y', 'let x', false],
        ['strict-var-let', 'function(){"use strict"; let y; { var x; }}', 'let y', 'let x', false],
        ['strict-shadow', 'function(){"use strict"; var x; { let y; }}', 'let y', 'let x', true],
        ['shared-switch-scope', 'function(){switch(a){case 0:let x; break; default:let y;}}', 'let y', 'let x', false],
        ['loop-lexical', 'function(){for(let x of a){var y;}}', 'var y', 'var x', false],
        ['sibling-scopes', 'function(){{let x;} {var y;}}', 'var y', 'var x', true],
        ['nested-function-scope', 'function(){let x; function f(){var y;}}', 'var y', 'var x', true],
        ['lexical-parameter', 'function({a:x}){const y=3;}', 'const y', 'const x', false],
        ['catch-pattern', 'function(){try{}catch({x}){var y;}}', 'var y', 'var x', false],
        ['simple-catch', 'function(){try{}catch(x){var y;}}', 'var y', 'var x', true],
        ['class-lexical', 'function(){class X{} let y;}', 'let y', 'let X', false],
        ['strict-eval', 'function(y){"use strict";}', '(y)', '(eval)', false],
        ['sloppy-eval', 'function(y){}', '(y)', '(eval)', true],
        ['strict-with', 'function(){with(o){}}', 'with', '"use strict"; with', false],
        ['simple-sloppy-param', 'function(x,y){}', ',y', ',x', true],
        ['simple-strict-param', 'function(x,y){"use strict";}', ',y', ',x', false],
        ['identifier-units', '𐐀', '𐐀', '🧪', false],
        ['identifier-continuation', 'a𐐀', '𐐀', '\u200d', true],
        ['quoted-nonidentifier', '"𐐀"', '𐐀', '🧪', true],
        ['method-param', '{m(x,y){}}', ',y', ',x', false],
        ['getter-arity', '{get x(/*ok*/){}}', '/*ok*/', 'a', false],
        ['setter-arity', '{set x(a){}}', '(a)', '(a,b)', false],
        ['setter-missing', '{set x(a){}}', '(a)', '()', false],
        ['setter-rest', 'class {static set [x](a){}}', '(a)', '(...a)', false],
        ['setter-binding', 'class {set x([a,b]){}}', '[a,b]', '{a,b}', true],
        ['setter-default', '{set x(a,){}}', 'a,', 'a=1,', true],
        ['ordinary-method-set', '{set(a){}}', '(a)', '(a,b)', true],
        ['directive-nonsimple', 'function(x){"use strict";}', '(x)', '(x=1)', false],
        ['directive-comment', 'function(x){/*a*/"use strict";}', '(x)', '(...x)', false],
        ['directive-not-first', 'function(x){0;"use strict";}', '(x)', '(...x)', true],
        ['inherited-strict-params', 'function(){"use strict"; return function(x,y){};}', ',y', ',x', false],
        ['class-strict-params', 'class {m(){ return function(x,y){}; }}', ',y', ',x', false],
        ['strict-outer-default', 'function(){"use strict"; return function(x){};}', '(x)', '(x=1)', true],
        ['sloppy-let-label', 'function(){ok:{}}', 'ok:', 'let:', true],
        ['escaped-let-label', 'function(){ok:{}}', 'ok:', String.raw`l\u0065t:`, true],
        ['let-label-jump', 'function(){ok: { break ok; }}', 'ok: { break ok', String.raw`l\u0065t: { break let`, true],
        ['let-label-duplicate', 'function(){let:{ok:{}}}', 'ok:', String.raw`l\u0065t:`, false],
        ['let-strict', 'function(){"use strict"; ok: {}}', 'ok:', String.raw`l\u0065t:`, false],
        ['let-label-not-declaration', 'function(){let a=1; ok: {}}', 'ok:', String.raw`\u006cet:`, true],
        ['let-label-not-property', 'function(){ok: {} let o={let:1};}', 'ok:', 'let:', true],
        ['let-label-comment', 'function(){ok: { /* let: */ }}', 'ok:', 'let /*name*/ :', true],
        ['literal-let-jump', 'function(){ok: while(x) { continue ok; }}', 'ok: while(x) { continue ok', String.raw`let: while(x) { continue \u{6c}et`, true],
    ]) replay({pug: name}, pug, `| 🧪\np(data=(${expr})\n  title=label)\nspan(hidden)`, remove, insert, [true, after]);
    const halfState = (await mode('simple-mode', 'simpleMode'))({
        start: [{regex: /\ud83e/, next: 'low'}], low: [{regex: /\uddea/, next: 'done'}],
        done: [{regex: /x/, token: 'keyword'}],
    });
    replay({factoryCase:'split-render'}, (await mode('simple-mode','simpleMode'))({
        start:[{regex:/\ud83e/, token:'string', push:'tail'}],
        tail:[{regex:/(?<low>.)/, token:m => m.input.charCodeAt(0) === 0xddea && m.groups.low === m[0] ? 'atom' : 'number', next:'next'}],
        next:[{regex:/x/, token:'keyword', pop:true}],
    }), 'βx\nx', 'β', '🧪');
    replay({factoryCase: 'simple-mode-half-transition'}, halfState, 'x\nx', 'x', '🧪x');
    replay({pug: 'pug-lexical-redeclaration'}, pug,
        'p(data=(function(){ var x; let y; })\n  title=label)', 'let y', 'let x', [true, false]);
} finally {
    rmSync(root, {recursive: true, force: true});
}
