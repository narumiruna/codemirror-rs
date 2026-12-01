import {setTimeout as delay} from 'node:timers/promises';
import {driveBrowser} from './browser-driver.mjs';

export default function drive(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page,evaluate,ready}) => {
        await ready('completionOracle');
        await evaluate('completionOracle.startPointer()');
        async function key(key,code,windowsVirtualKeyCode,modifiers=0,text) {
            const params = {key, code, windowsVirtualKeyCode, modifiers};
            await page('Input.dispatchKeyEvent',{type:'keyDown',...params,text});
            await page('Input.dispatchKeyEvent',{type:'keyUp',...params});
        }
        async function waitFor(expression) {
            for (let i=0; i<100; i++) {
                if (await evaluate(expression)) return;
                await delay(10);
            }
            throw Error(`not satisfied: ${expression}`);
        }
        async function click(index) {
            const {x,y} = await evaluate(`completionOracle.row(${index})`);
            for (const type of ['mousePressed','mouseReleased']) {
                await page('Input.dispatchMouseEvent',{type,x,y,button:'left',clickCount:1});
            }
            await evaluate('completionOracle.report("click")');
        }
        await key(' ','Space',32,2);
        await evaluate('completionOracle.report("space")');
        await waitFor('completionOracle.state() === "pending" && completionOracle.popupState() === "live"');
        await evaluate('completionOracle.report("ready"); completionOracle.sample("pointer-partial",0)');
        await evaluate('completionOracle.release()');
        await waitFor('completionOracle.state() === "active"');
        await evaluate('completionOracle.report("f10")');
        await key('l','KeyL',76,0,'l');
        await evaluate('completionOracle.report("type","l"); completionOracle.sample("pointer-stale",0); completionOracle.sample("pointer-stale-source",2)');
        await click(2);
        await click(1);
        await key('z','KeyZ',90,2);
        await evaluate('completionOracle.report("z"); completionOracle.finish()');
    });
}
