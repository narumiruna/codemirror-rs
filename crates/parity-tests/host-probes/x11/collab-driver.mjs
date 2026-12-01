import {driveBrowser} from './browser-driver.mjs';

export default function capture(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
        await ready('collabProbe');
        const report = name => evaluate(`collabProbe.report(${JSON.stringify(name)})`);
        async function type(text) {
            await page('Input.insertText',{text});
            await report('type');
        }
        async function click(index) {
            const point = await evaluate(`collabProbe.point(${index})`);
            await page('Input.dispatchMouseEvent',{type:'mousePressed',button:'left',clickCount:1,...point});
            await page('Input.dispatchMouseEvent',{type:'mouseReleased',button:'left',clickCount:1,...point});
            await report('click');
        }
        async function key(key,code,windowsVirtualKeyCode,label,modifiers=0) {
            const event = {key,code,windowsVirtualKeyCode,modifiers};
            await page('Input.dispatchKeyEvent',{type:'rawKeyDown',...event});
            await page('Input.dispatchKeyEvent',{type:'keyUp',...event});
            await report(label);
        }
        const functionKey = (num,label) => key(`F${num}`,`F${num}`,111+num,label);
        const undo = () => key('z','KeyZ',90,'undo',2);
        const redo = () => key('y','KeyY',89,'redo',2);
        const sync = () => functionKey(5,'sync');
        await report('initial');
        await type('x');
        await click(1);
        await type('y');
        await functionKey(2,'ack-a');
        await functionKey(3,'peer-a');
        await functionKey(4,'ack-b');
        await undo();
        await functionKey(6,'mark');
        await functionKey(7,'sync-mark');
        await sync();
        await click(0);
        await undo();
        await sync();
        await redo();
        await sync();
        await click(1);
        await redo();
        await sync();
        await evaluate('collabProbe.finish()');
    });
}
