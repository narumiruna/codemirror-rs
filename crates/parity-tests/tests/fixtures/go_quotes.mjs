// Replay with Node and the directory of SHA-512-pinned archives.
import {captureQuoteInput} from './quote_input_fixture.mjs';

await captureQuoteInput('go', [
    ['inside interpreted string', 'package p\nvar s = "😀| "', '"'],
    ['inside raw string with CRLF', 'package p\r\nvar s = `x\r\n😀| y`', '`'],
    ['before a raw string opener', 'package p\nvar s = |`字`', '`'],
    ['before an interpreted string opener', 'package p\nvar s = |"字"', '"'],
    ['inside an interpreted escape', 'package p\nvar s = "\\"| "', '"'],
    ['inside rune literal', "package p\nvar c = '| '", "'"],
    ['inside a raw string with a different quote', 'package p\nvar s = `😀| `', '"'],
    ['after a raw string', 'package p\nvar s = `x`|', '`'],
    ['inside a comment', 'package p\n// `x | y', '`'],
    ['before an untracked close', 'package p\nvar s = "x|"', '"'],
]);
