// “运行中”怎么排、怎么分组：文件夹跟着项目列表，文件夹里按会话打开的先后，状态怎么变都不挪。
import { store } from '../store.js';

const URGENT = ['waiting', 'error', 'running', 'done', 'idle'];
const KEEP = 200;
let order = []; // 会话编号，先打开的在前；存在页面偏好里
let before = new Map(); // 上次看到的：会话编号 → 哪个项目、哪种来源
let folded = new Set();

export function initRunning() {
  order = [...(store.prefs.runningOrder || [])];
  folded = new Set(store.prefs.foldedRunning || []);
  before = new Map();
  trackRunning();
}

/** 记住打开的先后。会话换了编号就接着用原来的位置；应用刚打开时先来的是临时编号，换成正式的就回到上次的位置。 */
export function trackRunning() {
  const now = new Map(store.live.map((id) => { const s = store.session(id); return [id, `${s.source} ${s.projectId}`]; }));
  const gone = now.size ? [...before].filter(([id]) => !now.has(id)) : []; // 重连后台时会空一下，不当成都关了
  const next = [...order];
  for (const [id, place] of now) {
    if (before.has(id)) continue;
    const i = gone.findIndex(([, p]) => p === place);
    const old = i < 0 ? null : gone.splice(i, 1)[0][0];
    const at = old ? next.indexOf(old) : -1;
    if (next.includes(id)) { if (at >= 0) next.splice(at, 1); } else if (at >= 0) next[at] = id; else next.push(id);
  }
  before = now;
  const closed = new Set(gone.map(([id]) => id));
  let extra = next.length - KEEP;
  const kept = next.filter((id) => !closed.has(id) && (now.has(id) || extra-- <= 0));
  if (kept.join('\n') === order.join('\n')) return;
  order = kept;
  store.setPref({ runningOrder: order });
}

/** 分好组的运行中会话。projects 是项目列表从上到下的顺序；不在里面的排最后。 */
export function runningGroups(projects) {
  const opened = new Map(order.map((id, i) => [id, i])), place = new Map(projects.map((p, i) => [p.id, i]));
  const by = new Map();
  for (const s of store.live.map((id) => store.session(id)).sort((a, b) => (opened.get(a.id) ?? KEEP * 2) - (opened.get(b.id) ?? KEEP * 2))) {
    if (by.has(s.projectId)) by.get(s.projectId).push(s); else by.set(s.projectId, [s]);
  }
  return [...by].map(([id, sessions]) => ({ id, sessions, many: sessions.length > 1, open: !folded.has(id) }))
    .sort((a, b) => (place.get(a.id) ?? place.size) - (place.get(b.id) ?? place.size));
}

/** 里面最要紧的状态。 */
export const mostUrgent = (sessions) => URGENT.find((state) => sessions.some((s) => (s.state || 'idle') === state)) || 'idle';

export function foldRunning(id) {
  if (!folded.delete(id)) folded.add(id);
  store.setPref({ foldedRunning: [...folded] });
}
