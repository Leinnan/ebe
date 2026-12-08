// Runs before a program on the engine in a browser (`pre_js` in the package's ebe.toml).
//
// Keeps what the program saves: the browser's own storage (IndexedDB) is mounted on /save
// and read in before the program starts, so files written there before are found.
// `ebegineKeepSaves()` writes the directory back, called by `ebegine::app::web::keep_saves`
// after the program wrote a file.

var Module = typeof Module !== 'undefined' ? Module : {};
Module.preRun = Module.preRun || [];
Module.preRun.push(function () {
    // a program that opens no file has no file system in its page, and nothing to save
    if (typeof FS === 'undefined' || typeof FS.mkdir !== 'function') {
        return;
    }
    try {
        FS.mkdir('/save');
        FS.mount(IDBFS, {}, '/save');
        addRunDependency('ebegine-save');
        FS.syncfs(true, function (err) {
            if (err) {
                console.warn('ebegine: could not read what was saved', err);
            }
            removeRunDependency('ebegine-save');
        });
    } catch (e) {
        console.warn('ebegine: no storage to save in', e);
    }
});

var ebegineSaving = false;
var ebeginePending = false;
function ebegineKeepSaves() {
    // one write at a time: a second asked for meanwhile runs when the first is done
    if (ebegineSaving) {
        ebeginePending = true;
        return;
    }
    ebegineSaving = true;
    FS.syncfs(false, function (err) {
        ebegineSaving = false;
        if (err) {
            console.warn('ebegine: could not keep what was saved', err);
        }
        if (ebeginePending) {
            ebeginePending = false;
            ebegineKeepSaves();
        }
    });
}
globalThis.ebegineKeepSaves = ebegineKeepSaves;
