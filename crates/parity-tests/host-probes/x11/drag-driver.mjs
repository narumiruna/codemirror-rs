import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {driveBrowser} from './browser-driver.mjs';

export default function capture(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready,nextEvent}) => {
        await ready('dragProbe');
        const report = (name,detail='-') => evaluate(`dragProbe.report(${JSON.stringify(name)},${JSON.stringify(detail)})`);
        await page('Input.setInterceptDrags',{enabled:true});
        async function waitForCursor(visible) {
            for (let i=0;i<60;i++) {
                if (await evaluate('dragProbe.hasCursor()') === visible) return;
                await delay(10);
            }
            assert.fail(`Drop cursor expected visible=${visible}`);
        }
        async function drag(action,modifiers=0) {
            const {start,target} = await evaluate('dragProbe.points()');
            await page('Input.dispatchMouseEvent',{type:'mousePressed',button:'left',buttons:1,clickCount:1,...start});
            // Start the browser drag before crossing the editor's selection threshold.
            const [{data}] = await Promise.all([
                nextEvent('Input.dragIntercepted'),
                page('Input.dispatchMouseEvent',{type:'mouseMoved',button:'left',buttons:1,x:start.x+7,y:start.y}),
            ]);
            const text = data.items.find(item=>item.mimeType==='text/plain')?.data;
            assert.equal(text,'é');
            await report('start',text);
            await page('Input.dispatchDragEvent',{type:'dragEnter',data,modifiers,...target});
            await page('Input.dispatchDragEvent',{type:'dragOver',data,modifiers,...target});
            await waitForCursor(true);
            await report('over');
            if (action === 'move') await evaluate('dragProbe.sample()');
            await page('Input.dispatchDragEvent',{type:action === 'cancel' ? 'dragCancel' : 'drop',data,modifiers,...target});
            await waitForCursor(false);
            await report(action);
        }
        async function undo() {
            const event = {key:'z',code:'KeyZ',windowsVirtualKeyCode:90,modifiers:2};
            await page('Input.dispatchKeyEvent',{type:'rawKeyDown',...event});
            await page('Input.dispatchKeyEvent',{type:'keyUp',...event});
            await report('undo');
        }
        await report('initial');
        await drag('move');
        await undo();
        await drag('copy',2);
        await undo();
        await drag('cancel');
        await page('Input.setInterceptDrags',{enabled:false});
        await evaluate('dragProbe.finish()');
    });
}
