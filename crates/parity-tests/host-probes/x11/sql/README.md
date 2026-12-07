# SQL completion in the native setup host

`browser.txt` is the result from Chrome for Testing 159.0.8154.6 with the pinned `@codemirror/lang-sql` 6.10.0. The native replay uses the same setup host, Xvfb and XTest driver as the setup probe. The first run installs `StandardSQL` with default table `[120, 55296]` and columns `zza` and `zzb`. Table `[120, 56320]` has only `wrong`. The second run installs a custom dialect. The default table has only `zza`. The keyword builder receives `[122, 122, 55296]` and supplies `zzb`. Both hosts must produce the same rows and accepted edit in both runs without replacing a surrogate. No database is involved.

1. Click after `z` in `where z;` and type `z`. Check the two completion labels and the selected row's presented pixel.
2. Press ArrowDown. Check key consumption and the two row pixels again.
3. Press Enter. Check the picked completion, transaction annotation, resulting text, caret and closed list.

On Linux, supply the build directory from `x11/replay.sh --build-only`, the pinned archive directory and the Chrome executable. The manifest must reference this checkout. The script builds only `sql_scene` and does not change the shared scene sources.

```sh
bash crates/parity-tests/host-probes/x11/sql/replay.sh "$build" "$archives" "$chrome"
```

The installed SQL module exports eight dialects, `SQLDialect`, `sql`, `keywordCompletionSource` and `schemaCompletionSource`. Its `sql` function installs language data sources. It does not implement a completion popup, a database client, or a separate SQL DOM renderer. This capture exercises the installed schema and custom keyword sources through the completion host; it does not test other fonts, display servers or input methods.
