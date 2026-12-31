// Test-only: the app's normal selection has already rendered an incremental patch.
document.title = 'reader-check';
(async () => {
    const call = async (method, params) => {
        const r = await webkit.messageHandlers.host.postMessage({method, params});
        if (!r.ok) throw Error();
        return r.result;
    };
    const field = document.querySelector("#input");
    if (!field?.disabled || !field.placeholder.includes("暂不能发送") ||
        !document.querySelector("#send")?.hidden || !document.querySelector("#stop")?.hidden) throw Error();
    const list = await call('history.list', {projectId:'w', limit:5});
    const match = await call('history.search', {query:'fixture'});
    const item = list.items[0];
    if (!item.live || item.provisional || item.source !== 'pi' || !match.projectIds.includes('w')) throw Error();
    if ('bindings' in list || 'terminal_id' in item || item.id === 'fixture-native') throw Error();
    const {session, messages, binding, before} = await call('session.open', {sessionId:item.id, limit:1});
    if (messages.length !== 1 || !before || session.id !== item.id) throw Error();
    const older = await call('session.read', {sessionId:item.id, before, binding, limit:5});
    if (older.messages.length !== 5) throw Error();
    await call('session.close', {sessionId:item.id});
    document.title = 'reader-ok';
})().catch(() => document.title = 'reader-failed');
