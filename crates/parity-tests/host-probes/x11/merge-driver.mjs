import {driveBrowser} from './browser-driver.mjs';

export default function capture(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
        await ready('mergeOracle');
        async function report(name) {
            await evaluate(`mergeOracle.settle().then(() => mergeOracle.report(${JSON.stringify(name)}))`);
        }
        async function click(expr,name) {
            const at = await evaluate(expr);
            await page('Input.dispatchMouseEvent',{type:'mousePressed',button:'left',clickCount:1,...at});
            await page('Input.dispatchMouseEvent',{type:'mouseReleased',button:'left',clickCount:1,...at});
            await report(name);
        }
        async function key(number) {
            const key = `F${number}`;
            const event = {key,code:key,windowsVirtualKeyCode:111+number};
            await page('Input.dispatchKeyEvent',{type:'rawKeyDown',...event});
            await page('Input.dispatchKeyEvent',{type:'keyUp',...event});
            await report(key.toLowerCase());
        }
        await evaluate('mergeOracle.settle().then(() => mergeOracle.sample())');
        await report('initial');
        await click('mergeOracle.collapse("b")','expand-b');
        await key(2);
        await click('mergeOracle.revert(0)','revert');
        await key(3);
        await click('mergeOracle.revert(0)','revert');
        await evaluate('mergeOracle.finish()');
    });
}
