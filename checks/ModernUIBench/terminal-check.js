// Only included in the explicit --terminal-check page. Inputs are fixed, and
// output must reach the actual xterm buffer before a check can pass.
(() => {
    const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
    function rowOf(text) {
        const b = term.buffer.active;
        for (let i = b.length - 1; i >= 0; i--) {
            if (b.getLine(i)?.translateToString(true) === text) return i;
        }
        return -1;
    }
    async function see(text) {
        for (let i = 0; i < 100; i++) {
            const y = rowOf(text);
            if (y >= 0) return y;
            await delay(45);
        }
        throw Error(text);
    }
    function key(key, code, keyCode, ctrlKey = false) {
        for (const type of ['keydown', 'keyup']) {
            term.textarea.dispatchEvent(new KeyboardEvent(type, {
                key, code, keyCode, ctrlKey, bubbles: true, cancelable: true
            }));
        }
    }
    function enter(line) {
        term.paste(line);
        key('Enter', 'Enter', 13);
    }
    async function run() {
        term.focus();
        enter("cd '中文 目录' && printf 'ATLAS_%s\\n' LINKED");
        await see('ATLAS_LINKED');
        host.postMessage('test:linked');
        await delay(220);
        term.paste("printf 'ATLAS_%s\\n' EDIxT");
        key("ArrowLeft","ArrowLeft",37);
        key("ArrowLeft","ArrowLeft",37);
        key("Delete","Delete",46);
        key("Enter","Enter",13);
        await see('ATLAS_EDIT');
        host.postMessage('test:edited');
        await delay(150);
        term.paste("false && ");
        key('c','KeyC',67,true);
        await delay(250);
        enter("printf 'ATLAS_%s\\n' SELECTED");
        const y = await see('ATLAS_SELECTED');
        term.select(0,y,'ATLAS_SELECTED'.length);
        window.dispatchEvent(new MouseEvent('mousedown', {button:2, bubbles:true, cancelable:true}));
        for (let i=0; !copied && i<60; i++) await delay(40);
        if (!copied) throw Error('right click');
        await delay(120);
        term.paste("printf 'PASTE_%s\\n' ");
        key('v','KeyV',86,true);
        await delay(180);
        key('Enter','Enter',13);
        await see('PASTE_ATLAS_SELECTED');
        host.postMessage('test:pasted');
        await delay(150);
        enter("printf 'ATLAS_%s\\n' BUSY; sleep 20");
        const busy = await see('ATLAS_BUSY');
        await delay(300);
        term.select(0,busy,'ATLAS_BUSY'.length);
        if (!term.hasSelection()) throw Error('selection');
        key('c','KeyC',67,true);
        await delay(250);
        enter("printf 'ATLAS_%s\\n' RESUMED");
        await see('ATLAS_RESUMED');
        host.postMessage('test:interrupted');
        await delay(220);
        enter("cd .. && printf 'ATLAS_%s\\n' PARENT");
        await see("ATLAS_PARENT");
        await delay(200);
        let resizeNo = 0;
        term.onResize(async ({cols, rows}) => {
            const id = ++resizeNo;
            await delay(120);
            if (id !== resizeNo) return;
            enter("printf 'ATLAS_SIZE_" + id + "_%s\\n' \"$(stty size)\"");
            try {
                await see("ATLAS_SIZE_" + id + "_" + rows + " " + cols);
                if (id === resizeNo) host.postMessage("test:files-stty-" + cols + "x" + rows);
            } catch (error) {
                if (id === resizeNo) host.postMessage("test:failed " + error.message);
            }
        });
        host.postMessage("test:files");
        key(String.fromCharCode(96),"Backquote",192,true);
    }
    let launched = false, copied = false;
    host.addEventListener('message', ({data}) => {
        if (data === 'test:copied') copied=true;
        if (data === 'test:start' && !launched) {
            launched = true;
            run().catch(e => host.postMessage('test:failed ' + e.message));
        }
    });
})();
