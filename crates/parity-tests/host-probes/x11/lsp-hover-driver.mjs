import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {driveBrowser} from './browser-driver.mjs';

export default function capture(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
        await ready('lspHover');
        async function until(expression) {
            for (let i=0; i<150; i++) {
                if (await evaluate(expression)) return;
                await delay(10);
            }
            assert.fail(`Timed out: ${expression}`);
        }
        const report = name => evaluate(`lspHover.report(${JSON.stringify(name)})`);
        async function key(key,code,windowsVirtualKeyCode) {
            const event = {key,code,windowsVirtualKeyCode};
            await page('Input.dispatchKeyEvent',{type:'rawKeyDown',...event});
            await page('Input.dispatchKeyEvent',{type:'keyUp',...event});
        }
        await report('initial');
        const point = await evaluate('lspHover.hit()');
        await page('Input.dispatchMouseEvent',{type:'mouseMoved',...point});
        await until('lspHover.count() === 1');
        await page('Input.insertText',{text:'x'});
        await until('lspHover.text() === "x🦀alpha"');
        await report('type');
        await until('lspHover.count() === 2');
        await key('F2','F2',113);
        assert.equal(await evaluate('lspHover.hasTooltip()'),false);
        await report('stale');
        await key('F3','F3',114);
        await until('lspHover.hasTooltip()');
        await report('fresh');
        await evaluate('lspHover.sample()');
        await key('ArrowRight','ArrowRight',39);
        await report('caret');
        await page('Input.insertText',{text:'y'});
        await until('!lspHover.hasTooltip()');
        await report('edit');
        await evaluate('lspHover.finish()');
    });
}
