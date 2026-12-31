// 左栏怎么看：项目排序、只看有会话在跑的、会话按来源和状态筛选。条件存在页面偏好里。
import { icon } from '../lib/dom.js';
import { cap, item, rule } from '../menu.js';
import { store } from '../store.js';
import { can } from './host.js';

const STATES = [['running', '正在运行'], ['waiting', '等你确认'], ['done', '刚完成'], ['idle', '空闲'], ['ended', '没在运行']];
export const look = () => ({ sort: 'manual', running: false, sources: [], states: [], ...store.prefs.look });

const filterOf = ({ sources, states }) => (can('historyFilter') && (sources.length || states.length) ? { ...(sources.length ? { sources } : {}), ...(states.length ? { states } : {}) } : null);
export function initLook() { store.filter = filterOf(look()); }

export function setLook(change) {
  const next = { ...look(), ...change };
  store.setLook(next, filterOf(next));
}

export const sorted = (list) => (look().sort === 'recent' ? [...list].sort((a, b) => (b.usedAt || 0) - (a.usedAt || 0)) : list);
export function seen(list) {
  if (!look().running) return list;
  const busy = new Set(store.live.map((id) => store.session(id).projectId));
  return list.filter((p) => busy.has(p.id) || store.projects.some((c) => c.worktreeOf === p.id && busy.has(c.id)));
}

/** 现在有哪些条件，写成一句话；没有就是空。 */
export function lookSays() {
  const { running, sources, states } = look();
  const names = [...(running ? ['有会话在跑的项目'] : []), ...(filterOf({ sources, states }) ? [...sources.map((id) => store.source(id).name), ...STATES.filter(([k]) => states.includes(k)).map(([, n]) => n)] : [])];
  return names.join('、');
}

export function lookMenu() {
  const v = look();
  const row = (to, label, checked) => item({ run: 'look-set', to, label, checked, lead: '<span class="slot"></span>' });
  return `${cap('项目排序')}${row('sort:manual', '手动顺序', v.sort === 'manual')}${row('sort:recent', '最近使用', v.sort === 'recent')}
    ${rule}${row('running', '只看有会话在跑的', v.running)}
    ${can('historyFilter') ? `${rule}${cap('会话来源')}${store.sources.map((s) => row(`source:${s.id}`, s.name, v.sources.includes(s.id))).join('')}${rule}${cap('会话状态')}${STATES.map(([k, n]) => row(`state:${k}`, n, v.states.includes(k))).join('')}` : ''}
    ${lookSays() ? rule + item({ run: 'look-clear', label: '清除筛选', lead: icon('x') }) : ''}`;
}

export function pickLook(to) {
  const v = look();
  const [kind, id] = to.split(':');
  const flip = (list) => (list.includes(id) ? list.filter((x) => x !== id) : [...list, id]);
  if (kind === 'sort') setLook({ sort: id });
  if (kind === 'running') setLook({ running: !v.running });
  if (kind === 'source') setLook({ sources: flip(v.sources) });
  if (kind === 'state') setLook({ states: flip(v.states) });
}
export const clearLook = () => setLook({ running: false, sources: [], states: [] });
