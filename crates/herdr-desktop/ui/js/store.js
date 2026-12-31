// 标签、项目、历史和运行中的会话。界面各处看到的同一个会话都来自这里。
import { call, on, send } from './bridge/index.js';

export const FIRST = 5;
const MORE = 20;
const listeners = new Set();
const changed = () => { for (const fn of listeners) fn(); };

/** 毫秒。找以前的 cc101 会话，超过这么久就说一声。 */
export const SLOW = { past: 5000 };

export const store = {
  sources: [], tags: [], palette: null, projects: [], capabilities: {}, prefs: {}, version: '', fullscreen: false,
  window: { kind: 'main', pinned: false }, // 单独窗口是 {kind: 'session', sessionId}
  sessions: new Map(),
  live: [],
  recent: new Map(), // 本窗成功关闭的 cc101；仅保留入口，恢复权限仍由后台核验
  rememberClosed(id) {
    const s = this.session(id);
    if (!/^cc[1-9][0-9]*$/.test(s?.source) || s.archived || s.hidden) return;
    const until = Date.now() + 300000;
    this.recent.set(id, until);
    const h = this.history.get(s.projectId);
    if (h && !this.filter) { h.ids = [id, ...h.ids.filter((x) => x !== id)]; changed(); }
    setTimeout(() => {
      if (this.recent.get(id) !== until) return;
      this.recent.delete(id);
      if (this.history.has(s.projectId)) this.loadHistory(s.projectId);
      changed();
    }, 300000);
  },
  history: new Map(), // projectId → {ids, next, total, status, failed, needsWindow, pastError, archivedTotal}
  archives: new Map(), // 同上，只放已归档的；打开过才有
  filter: null, // 只看某些来源、状态的会话：{sources?, states?}
  clones: [], // 启动时还没克隆完的

  onChange(fn) { listeners.add(fn); return () => listeners.delete(fn); },

  async init() {
    const data = await call('app.init');
    Object.assign(this, { version: data.version, sources: data.sources, tags: data.tags, palette: data.palette || null, projects: data.projects, capabilities: data.capabilities || {}, prefs: data.prefs || {}, fullscreen: Boolean(data.window?.fullscreen), clones: data.clones || [] });
    this.window = { kind: 'main', pinned: false, ...data.window };
    this.setAgents(data.agents);
  },

  project: (id) => store.projects.find((p) => p.id === id),
  source: (id) => store.sources.find((s) => s.id === id) || { id, name: id },
  session: (id) => store.sessions.get(id),

  merge(session) {
    const next = { ...this.sessions.get(session.id), ...session };
    if (!next.live) delete next.state;
    this.sessions.set(session.id, next);
    return next;
  },

  setAgents(agents) {
    const now = new Set(agents.map((a) => a.id));
    for (const id of this.live) if (!now.has(id)) this.merge({ ...this.sessions.get(id), live: false });
    // Missing evidence in a later snapshot revokes the previous empty-thread hint.
    this.live = agents.map((a) => this.merge({ firstPrompt: false, ...a }).id);
  },

  /** 会话视图里先看到变化时，侧栏跟着更新。 */
  update(session) {
    const old = JSON.stringify(this.sessions.get(session.id)), listed = this.live.includes(session.id);
    const next = this.merge(session);
    if (next.live && !this.live.includes(next.id)) this.live.push(next.id);
    if (!next.live) this.live = this.live.filter((id) => id !== next.id);
    if (JSON.stringify(next) !== old || listed !== Boolean(next.live)) changed();
    return next;
  },

  setPref(patch) {
    Object.assign(this.prefs, patch);
    send('prefs.set', { patch });
  },

  async loadHistory(projectId, { more = false, limit = FIRST } = {}) {
    const old = this.history.get(projectId);
    if (old?.status === 'loading') { old.again = true; return; }
    const entry = { ids: [], ...old, status: 'loading', again: false, stale: false };
    const at = this.moves;
    this.history.set(projectId, entry);
    changed();
    try {
      const page = await call('history.list', { projectId, limit: more ? MORE : limit, ...(more && entry.next ? { cursor: entry.next } : {}), ...(this.filter ? { filter: this.filter } : {}) });
      if (this.outdated(entry, at)) return;
      const ids = page.items.map((s) => this.merge(s).id);
      if (!this.filter && !more) for (const [id, until] of this.recent) {
        const s = this.session(id);
        if (until > Date.now() && s?.projectId === projectId && !s.live && !s.archived && !s.hidden && !ids.includes(id)) ids.unshift(id);
      }
      Object.assign(entry, { ids: more ? [...new Set([...entry.ids, ...ids])] : ids, next: page.next, total: Math.max(page.total || 0, ids.length), archivedTotal: page.archivedTotal || 0, failed: page.failed || [], needsWindow: page.cc101NeedsWindow === true, pastError: page.cc101Error || null, status: 'ready' });
      if (!entry.needsWindow && !entry.pastError && !this.pasts.get(projectId)?.finding) this.pasts.delete(projectId);
    } catch {
      entry.status = 'error';
    }
    changed();
    if (entry.again) this.loadHistory(projectId, { limit: Math.max(FIRST, entry.ids.length) }); else this.lookPast(projectId);
  },

  pasts: new Map(), // projectId → {wanted} 用户展开了、等列表先读到；{finding, slow} 正在找；{error} 没找到的原因
  /** 用户亲手展开了项目：没开 cc101 时顺便找以前的会话。自动展开和刷新不走这里，因为要启动 Docker 容器。 */
  wantPast(projectId) {
    if (!this.capabilities.cc101History || this.pasts.get(projectId)?.finding) return;
    this.pasts.set(projectId, { wanted: true });
    this.lookPast(projectId);
  },
  lookPast(projectId) {
    const h = this.history.get(projectId);
    if (!this.pasts.get(projectId)?.wanted || h?.status !== 'ready' || h.stale) return; // 还在读，读完再来
    if (h.needsWindow || h.pastError) this.findPast(projectId, 'discover'); else this.pasts.delete(projectId);
  },
  /** 单独发一次，不和普通刷新挤在一起；找完由普通刷新把会话读进来。 */
  async findPast(projectId, cc101) {
    const mine = { finding: true, slow: false };
    this.pasts.set(projectId, mine);
    changed();
    const timer = setTimeout(() => { mine.slow = true; changed(); }, SLOW.past);
    const limit = Math.max(FIRST, this.history.get(projectId)?.ids.length || 0);
    let error;
    try { error = (await call('history.list', { projectId, limit, cc101 })).cc101Error; } catch (err) { error = err.code === 'timeout' ? 'timeout' : 'unavailable'; }
    clearTimeout(timer);
    if (this.pasts.get(projectId) !== mine) return; // 又点了一次重试，以那次为准
    if (error) this.pasts.set(projectId, { error }); else this.pasts.delete(projectId);
    changed();
    this.loadHistory(projectId, { limit });
  },

  async loadArchived(projectId, { more = false } = {}) {
    const entry = { ids: [], ...this.archives.get(projectId), status: 'loading', stale: false };
    const at = this.moves;
    this.archives.set(projectId, entry);
    changed();
    try {
      const page = await call('history.list', { projectId, archived: true, limit: more ? MORE : Math.max(MORE, entry.ids.length), ...(more && entry.next ? { cursor: entry.next } : {}) });
      if (this.outdated(entry, at)) return;
      const ids = page.items.map((s) => this.merge(s).id);
      Object.assign(entry, { ids: more ? [...new Set([...entry.ids, ...ids])] : ids, next: page.next, status: 'ready' });
    } catch { entry.status = 'error'; }
    if (this.archives.has(projectId)) this.archives.set(projectId, entry);
    changed();
  },

  /** 只在侧栏里看得见的标记，由宿主保存。 */
  async mark(id, change) {
    await call('session.mark', { sessionId: id, ...change });
    if (!this.sessions.has(id)) return;
    this.merge({ ...this.sessions.get(id), ...change });
    changed();
  },

  moves: 0, // 归档过几次；读列表前后不一样，读到的就是旧的
  marking: 0, // 还没答复的归档

  /** 读列表时刚好归档了一条：这份不能用，不然那一行会闪回来。归档有了答复再重读。 */
  outdated(entry, at) {
    if (at === this.moves && !this.marking) return false;
    entry.status = 'ready';
    entry.stale = true;
    if (!this.marking) this.refreshStale(); else changed();
    return true;
  },
  refreshStale() {
    for (const [id, h] of this.history) if (h.stale) this.loadHistory(id, { limit: Math.max(FIRST, h.ids.length) });
    for (const [id, a] of this.archives) if (a.stale) this.loadArchived(id);
  },

  /** 归档或恢复：点下就收走，没成功的放回来。返回没成功的编号。 */
  async setArchived(ids, on) {
    const place = (list, to) => {
      for (const id of list) {
        const s = this.sessions.get(id);
        if (!s || Boolean(s.archived) === to) continue;
        this.merge({ ...s, archived: to });
        const h = this.history.get(s.projectId), a = this.archives.get(s.projectId);
        const order = (x, y) => Boolean(this.sessions.get(y).pinned) - Boolean(this.sessions.get(x).pinned) || this.sessions.get(y).updatedAt - this.sessions.get(x).updatedAt;
        const move = (entry, add) => { if (entry) entry.ids = add ? [...new Set([...entry.ids, id])].sort(order) : entry.ids.filter((x) => x !== id); };
        move(h, !to); move(a, to);
        if (h) { h.archivedTotal = Math.max(0, (h.archivedTotal || 0) + (to ? 1 : -1)); if (h.total !== undefined) h.total = Math.max(0, h.total + (to ? -1 : 1)); }
      }
      changed();
    };
    this.moves += 1;
    this.marking += 1;
    place(ids, on);
    let failed = ids;
    try {
      if (ids.length === 1) { await call('session.mark', { sessionId: ids[0], archived: on }); failed = []; } else failed = ((await call('session.markMany', { sessionIds: ids, archived: on }))?.failed || []).map((f) => f.sessionId);
    } finally {
      this.marking -= 1;
      this.moves += 1;
      if (failed.length) place(failed, !on);
      if (!this.marking) this.refreshStale();
    }
    return failed;
  },

  /** 几个会话一起改标记；返回没改成的。 */
  async markMany(ids, change) {
    const { failed = [] } = await call('session.markMany', { sessionIds: ids, ...change }) || {};
    const bad = new Set(failed.map((f) => f.sessionId));
    for (const id of ids) if (!bad.has(id) && this.sessions.has(id)) this.merge({ ...this.sessions.get(id), ...change });
    changed();
    return failed;
  },

  /** 从列表移除的，给恢复用。 */
  async allHidden(cursor) {
    const page = await call('history.hidden', { limit: MORE, ...(cursor ? { cursor } : {}) });
    return { ...page, items: page.items.map((s) => this.merge(s)) };
  },

  /** 存左栏的排序和筛选。换了会话筛选，读过的列表就作废重读。 */
  setLook(look, filter) {
    this.setPref({ look });
    if (JSON.stringify(filter) !== JSON.stringify(this.filter)) { this.filter = filter; this.history.clear(); }
    changed();
  },

  /** 全部项目里已归档的，给设置页用。 */
  async allArchived(cursor) {
    const page = await call('history.archived', { limit: MORE, ...(cursor ? { cursor } : {}) });
    return { ...page, items: page.items.map((s) => this.merge(s)) };
  },

  async search(query) {
    const { projectIds, sessions } = await call('history.search', { query });
    return { projectIds: new Set(projectIds), ids: sessions.map((s) => this.merge(s).id) };
  },
};

/** 换编号：把旧编号出现的每个地方都换掉。 */
store.rename = (from, session) => {
  store.sessions.set(session.id, { ...store.sessions.get(from), provisional: false, ...session });
  if (from !== session.id) store.sessions.delete(from);
  const swap = (ids) => [...new Set(ids.map((id) => (id === from ? session.id : id)))];
  store.live = swap(store.live);
  for (const h of [...store.history.values(), ...store.archives.values()]) h.ids = swap(h.ids);
  changed();
};

// 别的窗口改了偏好。
on('prefs.changed', ({ patch }) => { Object.assign(store.prefs, patch); changed(); });
on('tree.changed', ({ tags, projects, palette }) => { Object.assign(store, { tags, projects, ...(palette ? { palette } : {}) }); changed(); });
on('sources.changed', ({ sources }) => {
  if (!Array.isArray(sources)) return;
  store.sources = sources;
  changed();
});
on('agents.changed', ({ agents }) => { store.setAgents(agents); changed(); });
on('history.changed', ({ projectId }) => {
  const entry = store.history.get(projectId);
  if (entry) store.loadHistory(projectId, { limit: Math.max(FIRST, entry.ids.length) });
  if (store.archives.has(projectId)) store.loadArchived(projectId);
});
