// node crates/legacy-modes/tests/fixtures/clike_callbacks.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'clike-callbacks.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), root, {offline:true});
    const {clike} = await import(pathToFileURL(join(dirname(install('@codemirror/legacy-modes').path), 'mode/clike.js')));
    const {EditorState} = await load('@codemirror/state');
    const {StreamLanguage, indentUnit, syntaxTree, getIndentation} = await load('@codemirror/language');
    const {StringStream} = await load('@codemirror/streamparser');
    const {getStyleTags} = await load('@lezer/highlight');
    const context = c => [c.type, c.info ?? null, c.indented, c.column, c.align];
    const observe = s => {
        const stack = [];
        for (let c = s.context; c; c = c.prev) stack.unshift(context(c));
        return [s.prevToken, s.startOfLine, s.indented, Object.hasOwn(s, "typeAtEndOfLine") ? s.typeAtEndOfLine ?? null : "missing", !!s.tokenize, s.label ?? null, stack];
    };
    const probes = ['{}', 'case x:', '}', '{', 'x'];
    for (const [id, source, remove, insert] of [
        ['history', 'seed;\n\tkey\n/* ignored\n */\n\nx!\nmask; x\nopen\n  tail\nx\nstop\nz\n;\n{', 'key', 'other'],
        ['chunk', 'seed;\nkey(\nopen\n' + 'm'.repeat(512) + '\n' + 'b'.repeat(35) + '\nmiddle\nstop\n)\nx!\ncarry', 'middle','stop'],
        ['resume', 'seed;\nkey(\nopen\n  middle\nstop\n)\nx!\ncarry\nnext', 'middle', 'stop'],
        ['owned', 'seed;\nkey\nx!\ncarry\nnext', 'carry', 'drop'],
        ['options', 'seed;\nbranch make Name(\n\t@ns::x ^q #42 _r fixed yes)\nType\nf(\n%\n)\n"str\ning"\nswitch {\nbody\ncase\n}\n{', 'make', 'plain'],
        ['off', 'seed;\nkey(\nx\n)\n{\ny\n}\nmutate\nbonus\n!\nx', 'key(', 'key'],
    ]) {
        let events;
        const parser = clike({name:'stateful', keywords:{branch:0, '10':true, key:true, '2':true, '02':true, make:true, switch:true},
            types:{Type:true}, builtin:{fixed:true}, atoms:{yes:true}, blockKeywords:{branch:true}, defKeywords:{make:true},
            isReservedIdentifier:w => w === '_r', isPunctuationChar:/[()[\]{};,%]/, numberStart:/#/, number:/^#[0-9]+/,
            isOperatorChar:/[!^]/, isIdentifierChar:/[\w-]/, namespaceSeparator:'::', multiLineStrings:true,
            typeFirstDefinitions:true, styleDefs:id !== 'options', statementIndentUnit:7, dontAlignCalls:true,
            indentStatements:id !== 'off', indentSwitch:id !== 'off', dontIndentStatements:/^(branch|mutate)$/,
            allmanIndentation:id === 'history', languageData:{fixture:'callbacks'},
            hooks:{
                '@'(s, st) { if (st.context.type === ')') s.eat('n'); return false; },
                '%'(s, st) { st.label = 'from-char'; return 'meta'; },
                token(s, st, style) {
                    events?.push([s.current(),s.column(),style,observe(st)]);
                    switch (s.current()) {
                        case 'seed': st.label = 'seed'; break;
                        case 'key': case 'other': st.label = s.current(); break;
                        case 'x': {
                            s.eat('!');
                            // Computed string; this exact value becomes the next prevToken.
                            return [st.label === 'key' ? 'atom' : 'number', 'strong'].join(' ');
                        }
                        case 'carry': if (st.prevToken?.includes(' strong')) return st.prevToken; break;
                        case 'mask': return null;
                        case 'branch': return ''; // prevToken becomes curPunc (newstatement).
                        case 'make': return 'atom'; // isDefKeyword takes precedence over this.
                        case 'open': {
                            const label = st.label;
                            st.label = null;
                            st.tokenize = (s, st) => {
                                s.skipToEnd();
                                if (s.current() === 'stop') st.tokenize = null;
                                return label === 'key' ? 'string' : 'number';
                            };
                            break;
                        }
                        case 'mutate': st.context.align = true; st.context.column = 12; break;
                        case 'bonus': st.indented = 9; break;
                        case 'z': if (st.prevToken === 'string') return 'def'; break;
                        case '!': return '';
                    }
                },
                indent(st, ctx, after, unit) {
                    if (after === 'bonus') return ctx.column + unit + (st.label === 'key' ? 1 : 0);
                    if (after === 'case') return -unit;
                }
            }
        });
        function raw(doc) {
            const st = parser.startState(3), lines = [];
            for (const line of doc.split('\n')) {
                const s = new StringStream(line, 8, 3), tokens = [];
                events = [];
                while (!s.eol()) {
                    s.start = s.pos;
                    const style = parser.token(s,st);
                    assert.ok(s.pos > s.start);
                    tokens.push([s.start,s.pos,style ?? null]);
                }
                lines.push([tokens,events,observe(st)]);
            }
            events = undefined;
            return lines;
        }
        function snapshot(state) {
            const spans = [];
            syntaxTree(state).iterate({enter(n) {
                const tags = getStyleTags(n)?.tags;
                if (tags?.length) spans.push([n.from,n.to,tags.map(t => [t.name,...t.modified.map(m=>m.name)].join('.'))]);
            }});
            const indents = state.doc.toJSON().map((_,i) => getIndentation(state,state.doc.line(i+1).from));
            return {spans,indents,raw:raw(state.doc.toString())};
        }
        const state = EditorState.create({doc:source,extensions:[StreamLanguage.define(parser),EditorState.tabSize.of(8),indentUnit.of('   ')]});
        const at = source.indexOf(remove);
        const warm = (original, old, text) => {
            events = [];
            const next = original.update({changes:{from:at,to:at+old.length,insert:text}}).state;
            if (id === 'chunk') {
                const prefix = syntaxTree(original).children[0];
                assert.ok(prefix.length >= 512 && prefix === syntaxTree(next).children[0]);
                assert.ok(events.length && !events.some(([token]) => token === 'seed'));
            }
            events = undefined;
            return next;
        };
        const changed = warm(state,remove,insert);
        const before = snapshot(state), after = snapshot(changed);
        assert.deepEqual(snapshot(warm(changed,insert,remove)),before);
        console.log(JSON.stringify({id, source,remove,insert,before,after,autocomplete:parser.languageData.autocomplete,
            trigger:probes.map(s=>parser.languageData.indentOnInput.test(s))}));
    }
} finally { rmSync(root, {recursive:true,force:true}); }
