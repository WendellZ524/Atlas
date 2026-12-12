const host = window.chrome.webview;
const term = new Terminal({
    fontFamily: 'Consolas, "Microsoft YaHei Mono", monospace',
    fontSize: 15,
    theme: {background: '#111827'},
    scrollback: 5000
});
const fit = new FitAddon.FitAddon();
term.loadAddon(fit);
term.open(document.body);
term.onData(text => host.postMessage('i' + text));
host.addEventListener('message', ({data}) => {
    if (data === "f") term.focus();
    if (data.startsWith("w")) term.write(data.slice(1));
    if (data.startsWith("p")) term.paste(data.slice(1));
});
let last;
new ResizeObserver(() => {
    if (!document.body.clientWidth || !document.body.clientHeight) return;
    fit.fit();
    const size = 'r' + term.cols + ',' + term.rows;
    if (last !== size) host.postMessage(last = size);
}).observe(document.body);

window.addEventListener("keydown", e => {
    if (e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey && e.code === "Backquote") {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat) host.postMessage("toggle");
    }
}, true);
term.attachCustomKeyEventHandler(e => {
    if (!e.ctrlKey || e.altKey || e.metaKey) return true;

    const copy = e.code === 'KeyC' && (e.shiftKey || term.hasSelection());
    const paste = e.code === 'KeyV';
    if (!copy && !paste) return true;
    e.preventDefault();
    if (e.type === 'keydown' && !e.repeat) {

        if (copy && term.hasSelection()) document.execCommand('copy');
        if (paste) host.postMessage('paste');
    }
    return false;
});
window.addEventListener('dragover', e => {
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
});
window.addEventListener('drop', e => {
    e.preventDefault();
    const files = Array.from(e.dataTransfer.files);
    if (files.length) host.postMessageWithAdditionalObjects('drop', files);
});
