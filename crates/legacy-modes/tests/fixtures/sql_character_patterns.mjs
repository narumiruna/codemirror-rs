// node sql_character_patterns.mjs <verified archive directory>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'legacy-sql-characters.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {sql} = await import(pathToFileURL(join(root, 'mode', 'sql.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    for (const [name, patterns, keys, source] of [
        ['split', [['^[\\uD800-\\uDBFF]','u'], ['^[\\uDC00-\\uDFFF]','u'], ['^X$','i']], [0,1,2], 'xX🙂!\ud800 \udc00'],
        ['global', [['[a-z]','gi'],['(?<=^)@',''],['[^a-z0-9 ]','i']], [0,1,2], 'aa@@#;; A&&a!A'],
        ['same-object', [['[a-z#]','gy'],['^(?!x)[a-z]','i']], [0,0,1], '#AaaA a#Bz;'],
        ['lookahead', [['(?=(.))\\1','i'],['.','y'],['.','u']], [0,1,2], 'aA🙂\ud800'],
    ]) {
        const objects = patterns.map(([source, flags])=>new RegExp(source, flags));
        const [operatorChars, brackets, punctuation] = keys.map(i=>objects[i]);
        const parser = sql({operatorChars, brackets, punctuation});
        const state = parser.startState(2);
        const stream = new StringStream(source,4,2);
        const tokens=[];
        while (!stream.eol()) {
            stream.start = stream.pos;
            const style = parser.token(stream,state);
            tokens.push([stream.start,stream.pos,style??null,objects.map(re=>re.lastIndex)]);
        }
        const units=Array.from({length:source.length},(_,i)=>source.charCodeAt(i));
        console.log(JSON.stringify({name,patterns,keys,units,tokens}));
    }
} finally {rmSync(scratch,{recursive:true,force:true});}
