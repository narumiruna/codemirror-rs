import {driveBrowser} from './browser-driver.mjs';

export default function capture(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
        await ready('gotoProbe');
        const report=name=>evaluate(`gotoProbe.report(${JSON.stringify(name)})`);
        async function key(key,code,windowsVirtualKeyCode,modifiers=0) {
            const event={key,code,windowsVirtualKeyCode,modifiers};
            await page('Input.dispatchKeyEvent',{type:'rawKeyDown',...event});
            if(key==='Enter') await page('Input.dispatchKeyEvent',{type:'char',...event,text:'\r'});
            await page('Input.dispatchKeyEvent',{type:'keyUp',...event});
        }
        const open=()=>key('g','KeyG',71,3);
        await report('initial');
        for(const [value,accept] of [['32:2',true],['-8',true],['99',false],['x',true],['99',true]]) {
            await open(); await report('open');
            await page('Input.insertText',{text:value}); await report('input');
            if(value==='32:2') {
                await key('ArrowLeft','ArrowLeft',37,8);
                await report('input');
                await page('Input.insertText',{text:'2'});
                await report('input');
            }
            if(accept) await key('Enter','Enter',13);
            else await key('Escape','Escape',27);
            await report(accept?'submit':'cancel');
        }
        await evaluate('gotoProbe.finish()');
    });
}
