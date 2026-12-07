// Use the setup scene's real input, layout, completion list and pixel reader.
// Change the language, not the host. Fail if the shared scene changes shape.
import assert from 'node:assert/strict';
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';

const setup = fileURLToPath(new URL('../setup/', import.meta.url));
const scratch = process.argv[2];
const exact = process.argv[3] === 'keyword';
const columns = exact ? '["zza"]' : '["zza", "zzb"]';
const jsConfig = `schema:{'x\\ud800':${columns},'x\\udc00':['wrong']},defaultTable:'x\\ud800'`;
const builder = exact ? `dialect:SQLDialect.define({keywords:'zz\\ud800'}),
    keywordCompletion:label=>({label:label==='zz\\ud800'?'zzb':label}),` : '';
function adapt(file, dest, changes) {
    let source = readFileSync(join(setup, file), 'utf8').replaceAll('\r\n', '\n');
    for (const [old, next] of changes) {
        assert(source.includes(old), `${file}: missing ${old}`);
        source = source.replaceAll(old, next);
    }
    writeFileSync(join(scratch, dest), source);
}
mkdirSync(join(scratch,'src/bin'), {recursive:true});
adapt('main.rs','src/bin/sql_scene.rs',[
    ['--go','--sql'], ['var v=z; var zzA,zzB=1,2','where z;'],
    ['codemirror_rs::language::go::utf16::go_extension()',`{
                    use codemirror_rs::language::sql::{SqlNamespace, SqlUnitSchemaConfig};
                    let stock = [120, 0xd800];
                    let columns = |names: &[&str]| SqlNamespace::Completions(names.iter()
                        .map(|s| s.encode_utf16().collect::<Vec<_>>().into()).collect());
                    let schema = SqlNamespace::Namespaces(vec![(stock.to_vec(), columns(&${columns})),
                        (vec![120, 0xdc00], columns(&["wrong"]))]);
                    let config = SqlUnitSchemaConfig {
                        schema: Some(&schema), default_table: Some(&stock), ..Default::default()
                    };
                    ${exact ? `use codemirror_rs::language::sql::{SqlLanguage, SqlUnitDialectSpec};
                    let dialect = SqlLanguage::define_units(SqlUnitDialectSpec {
                        keywords: &[122, 122, 0xd800], ..Default::default()
                    });
                    dialect.utf16_support_units_with(false, config, false, |label, _| {
                        use codemirror_rs::autocomplete::utf16::{Completion, PickedCompletion};
                        let label = if label == [122,122,0xd800] { &[122,122,98] } else { label };
                        std::sync::Arc::new(PickedCompletion::from(&Completion::new(label)))
                    })` : 'codemirror_rs::language::sql::SqlDialect::StandardSql.language().utf16_support_units(false, config, false)'}
                }`],
]);
adapt('browser.mjs','browser.mjs',[
    ['#go','#sql'], ["(await import('@codemirror/lang-go')).go()", `(await (async () => {
        const {sql,SQLDialect}=await import('@codemirror/lang-sql'); return sql({${builder}${jsConfig}})
    })())`],
    ['var v=z; var zzA,zzB=1,2','where z;'],
]);
adapt('drive.c','drive.c',[['go-','sql-']]);
adapt('driver.mjs','driver.mjs',[["'../browser-driver.mjs'", JSON.stringify(new URL('../browser-driver.mjs', import.meta.url).href)], ['#go','#sql'], ['go-', 'sql-']]);
writeFileSync(join(scratch,'sql-driver.mjs'),"import drive from './driver.mjs'; export default (chrome,args,url) => drive(chrome,args,url+'#sql');\n");
adapt('replay.sh','replay.sh',[
    ['if [[ ${1:-} == --go ]]; then expected=$here/../go/browser.txt; fi',''],
    ['./target/debug/setup ','./target/debug/sql_scene '],
]);
