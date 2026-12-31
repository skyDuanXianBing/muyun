// 侧栏：分组（颜色标签）→ 项目 → 会话，下面是运行中的 agent。
// 下面拼列表的函数都返回数组，一项就是一行（一个元素），更新时只换变了的行。
import { $, STATUS_WORD, chevron, debounce, esc, focusOn, icon, passFocus, putRows, statusIcon } from '../lib/dom.js';
import { when } from '../lib/format.js';
import { FIRST, store } from '../store.js';
import { archiveButton, can, canEnd, plainTag } from './host.js';
import { clearLook, initLook, lookSays, seen, sorted } from './look.js';
import { held, initRename, inputHtml, nameOf, renaming } from './rename.js';
import { foldRunning, initRunning, mostUrgent, runningGroups, trackRunning } from './running.js';
import { pastRow } from './past.js';
import { extendFrom, initSelect, isPicked, pickBar, prunePicked } from './select.js';

const state = { current: null, query: '', found: null, full: new Set(), archived: new Set(), still: false };
const MISSING = { gone: '文件夹不在了', denied: '没有权限打开', offline: '磁盘没有挂上' };
let openTags, openProjects, foldedGroups;

export function initSidebar() {
  openTags = new Set(store.prefs.openTags || store.tags.map((t) => t.id));
  openProjects = new Set(store.prefs.openProjects || []);
  foldedGroups = new Set(store.prefs.foldedGroups || []);
  initLook();
  initRunning();
  initRename(render);
  initSelect($('#tree'), render);
  store.onChange(() => { loadOpen(); trackRunning(); render(); });
  $('#q').addEventListener('input', (e) => {
    state.query = e.target.value.trim();
    if (!state.query) state.found = null;
    render();
    search(state.query);
  });
  $('#side').addEventListener('keydown', arrows);
  setInterval(render, 60000); // “几分钟前”要跟着走
  loadOpen();
  render();
}

/** ↑ ↓ 在行之间移动，→ 到这一行的“更多”，← 回来；“运行中”文件夹的第一行再按 ← 到收起的开关。 */
function arrows(e) {
  if (e.metaKey || e.ctrlKey || e.altKey || !e.target.matches('#tree button, #agents button')) return;
  const box = e.target.closest('[data-menu]');
  let to;
  if (e.key === 'ArrowRight') to = e.target.closest('.acts') ? e.target.nextElementSibling : e.target.matches('.fold') ? $('button', box) : box && $('[data-do=menu]', box);
  else if (e.key === 'ArrowLeft') to = box && (e.target.closest('.acts') ? $('button', box) : $('.fold', box));
  else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    const rows = [...document.querySelectorAll('#tree button, #agents button')].filter((b) => !b.closest('.acts') && !b.matches('.fold'));
    to = rows[rows.indexOf(box ? $('button', box) : e.target) + (e.key === 'ArrowDown' ? 1 : -1)];
  }
  if (e.shiftKey) {
    // ⇧↑ ⇧↓ 连着选，只在同一类的行之间。
    const next = to?.closest('[data-menu]');
    if (!box || !next || next.dataset.menu !== box.dataset.menu || !next.closest('#tree')) return;
    e.preventDefault();
    const { key } = to.dataset;
    if (extendFrom(box.dataset.menu, box.dataset.id, next.dataset.id)) $(`[data-key="${CSS.escape(key)}"]`)?.focus();
    return;
  }
  if (!to) return;
  e.preventDefault();
  focusOn(to);
}

const search = debounce(async (query) => {
  if (!query) return;
  let found;
  try { found = await store.search(query); } catch { found = { failed: true, projectIds: new Set(), ids: [] }; }
  if (query !== state.query) return;
  state.found = found;
  render();
}, 120);

function loadOpen() {
  for (const id of openProjects) if (store.project(id) && !store.history.has(id)) store.loadHistory(id);
}

const saveOpen = () => store.setPref({ openTags: [...openTags], openProjects: [...openProjects], foldedGroups: [...foldedGroups] });
const flip = (set, id) => (set.has(id) ? set.delete(id) : set.add(id));

export function clearSearch() {
  $('#q').value = '';
  Object.assign(state, { query: '', found: null });
  render();
}

export function renameInSidebar(from, to) {
  if (state.current === from) state.current = to;
  if (state.found) state.found.ids = [...new Set(state.found.ids.map((id) => (id === from ? to : id)))];
}

export function setCurrent(sessionId) { state.current = sessionId; render(); }

/** 让某个分组在侧栏里看得见。 */
export function revealTag(id) {
  openTags.add(id);
  saveOpen();
  render();
  document.querySelector(`[data-key="t-${CSS.escape(id)}"]`)?.focus();
}
/** 换了颜色编号就变了，展开状态跟着走。 */
export function swapTag(from, to) { if (openTags.delete(from)) openTags.add(to); saveOpen(); render(); }

/** 让某个项目在侧栏里看得见；expand 为假时只展开它所在的分组。 */
export function reveal(projectId, expand = true) {
  const project = store.project(projectId);
  if (!project) return;
  if (!seen([project]).length) clearLook(); // 被筛掉了就先取消筛选，不然找不到它
  const fresh = (expand && !openProjects.has(projectId)) || !openTags.has(project.tagId);
  if (expand) openProjects.add(projectId);
  if (childOf(project)) foldedGroups.delete(project.worktreeOf);
  openTags.add(project.tagId);
  if (fresh) saveOpen();
  loadOpen();
  render();
  if (fresh) document.querySelector(`[data-proj="${CSS.escape(projectId)}"]`)?.scrollIntoView({ block: 'nearest' });
}

const replaced = new Map(); // 打不开的旧项目 → 从新位置加的那个，只记在本次运行里
export function setReplaced(from, to) { replaced.set(from, to); render(); }

/** 拖动时先不重画，免得正在拖的那一行被换掉。 */
export function holdSidebar(on) { state.still = on; if (!on) render(); }

/* ---------- 工作树跟在原项目下面 ---------- */
const childOf = (p) => p.worktreeOf && store.project(p.worktreeOf)?.tagId === p.tagId;
export const topProjects = (tagId) => store.projects.filter((p) => p.tagId === tagId && !childOf(p));
/** 项目列表从上到下的手动顺序，不管收起、筛选和“最近使用”，这样“运行中”不会跟着使用变。 */
const allProjects = () => store.tags.flatMap((t) => topProjects(t.id).flatMap((p) => [p, ...store.projects.filter((c) => c.worktreeOf === p.id && childOf(c))]));
export const groupFolded = (id) => foldedGroups.has(id);
export function setGroupFolded(id, on) { if (on) foldedGroups.add(id); else foldedGroups.delete(id); saveOpen(); render(); }

/** 点了以后按钮就换成“正在找”，焦点交给项目那一行。 */
function findPast(id, how) {
  store.findPast(id, how);
  if (document.activeElement === document.body) passFocus($(`#tree [data-key="p-${CSS.escape(id)}"]`));
}

export function openAllProjects(tagId, on) {
  for (const p of store.projects) if (p.tagId === tagId) { if (on) openProjects.add(p.id); else openProjects.delete(p.id); }
  if (on) openTags.add(tagId);
  saveOpen();
  loadOpen();
  if (on) for (const p of store.projects) if (p.tagId === tagId) store.wantPast(p.id);
  render();
}
export function openAllTags(on) { openTags = new Set(on ? store.tags.map((t) => t.id) : []); saveOpen(); render(); }

/** 左栏里现在看得见的会话，从上到下；只在“运行中”出现的排在后面。当前会话收在文件夹里时，从那个文件夹的位置接着走。 */
export const visibleSessions = () => [...new Set([...document.querySelectorAll('#tree [data-do=open], #agents [data-do=open], #agents .run-group.has')].map((n) => (n.matches('.run-group') ? state.current : n.dataset.id)))];

export const sidebarActions = {
  tag(id) {
    const box = $(`#tree [data-grp="${CSS.escape(id)}"]`), top = $('#tree').getBoundingClientRect().top;
    const stuck = box?.getBoundingClientRect().top < top;
    flip(openTags, id);
    saveOpen();
    render();
    // 标题正吸在顶上时收起，下面的内容一下子没了：让标题留在原处。
    const now = stuck && $(`#tree [data-grp="${CSS.escape(id)}"]`);
    if (now) $('#tree').scrollTop += now.getBoundingClientRect().top - top;
  },
  proj(id) { flip(openProjects, id); saveOpen(); loadOpen(); if (openProjects.has(id)) store.wantPast(id); render(); },
  more(id) {
    const h = store.history.get(id);
    if (state.full.has(id) && !h.next) state.full.delete(id);
    else { state.full.add(id); if (h.next) store.loadHistory(id, { more: true }); }
    render();
  },
  'history-retry': (id) => store.loadHistory(id),
  'past-find': (id) => findPast(id, 'discover'),
  'past-retry': (id) => findPast(id, 'retry'),
  archived(id) { flip(state.archived, id); if (state.archived.has(id)) store.loadArchived(id); render(); },
  'run-group'(id) { foldRunning(id); render(); },
  'archived-more': (id) => store.loadArchived(id, { more: Boolean(store.archives.get(id)?.next) }),
};

/** 每一行右边的“更多”。菜单内容在 menus.js，右键打开的也是它。 */
const more = (key, id, name, extra = '') => `<span class="acts"><button class="icon-btn" data-do="menu" data-key="${key}-${esc(id)}" data-name="${esc(name)}" aria-haspopup="menu" aria-label="${esc(name)}：更多" title="更多"${extra && key !== 'oa' && key !== 'os' ? '' : ' tabindex="-1"'}>${icon('more')}</button>${extra}</span>`;
const marks = (s) => (s.pinned || s.unread ? `<span class="marks">${s.pinned ? `${icon('pin')}<span class="sr">已置顶</span>` : ''}${s.unread ? '<i class="new"></i><span class="sr">未读</span>' : ''}</span>` : '');
const editRow = (cls, lead) => `<div class="row editing ${cls}">${lead}${inputHtml()}</div>`;

const CHOSEN = '<span class="sr">已选中</span>';
const picked = (kind, id) => (isPicked(kind, id) ? ' picked' : '');

function sessionRow(id) {
  const s = store.session(id);
  const slot = `<span class="slot">${s.state ? statusIcon(s.state) : ''}</span>`;
  if (renaming('sess', id, 'tree')) return editRow('sess', slot);
  const title = nameOf('sess', id, s.title);
  return `<div class="item-row sess-row${s.unread ? ' unread' : ''}${picked('sess', id)}" data-menu="sess" data-id="${esc(id)}"><button class="row sess" data-do="open" data-id="${esc(id)}" data-key="s-${esc(id)}" ${id === state.current ? 'aria-current="true"' : ''} title="${esc(title)}">
    ${slot}<span class="t cut">${esc(title)}</span>${isPicked('sess', id) ? CHOSEN : ''}${marks(s)}<span class="src">${esc(store.source(s.source).name)}</span><span class="when">${when(s.updatedAt)}</span></button>${more('os', id, title, archiveButton(s, title, 's'))}</div>`;
}

function archivedRows(project, h) {
  if (!h.archivedTotal) return [];
  const id = esc(project.id);
  const open = state.archived.has(project.id);
  const a = store.archives.get(project.id);
  const head = `<button class="row sess more-row" data-do="archived" data-id="${id}" data-key="z-${id}" aria-expanded="${open}"><span class="slot">${icon('archive')}</span>已归档（${h.archivedTotal}）${chevron}</button>`;
  if (!open) return [head];
  const foot = a?.status === 'error' ? `<div class="hint-row">没读到已归档的会话<button class="link" data-do="archived-more" data-id="${id}">重试</button></div>`
    : a?.status === 'loading' && !a.ids.length ? '<div class="hint-row" role="status" aria-label="正在读取会话"><i class="sk"></i></div>'
      : a?.next ? `<button class="row sess more-row" data-do="archived-more" data-id="${id}" data-key="zm-${id}"><span class="slot"></span>${a.status === 'loading' ? '正在读取' : '展开更多'}</button>` : '';
  return [head, `<div class="archived">${(a?.ids || []).map(sessionRow).join('')}${foot}</div>`];
}

/** 搜到的会话，已归档的不算。 */
const hits = (found) => found.ids.filter((id) => !store.session(id).archived);

function historyRows(project) {
  const { found } = state;
  if (found) {
    const rows = hits(found).filter((id) => store.session(id).projectId === project.id).map(sessionRow);
    return rows.length ? rows : [`<div class="hint-row"><span class="cut">${project.name.toLowerCase().includes(state.query.toLowerCase()) ? '项目名匹配' : project.path.toLowerCase().includes(state.query.toLowerCase()) ? esc(project.path) : '分组名匹配'}</span></div>`];
  }
  const h = store.history.get(project.id);
  if (!h || (h.status === 'loading' && !h.ids.length)) return ['<div class="hint-row" role="status" aria-label="正在读取会话"><i class="sk"></i></div>', '<div class="hint-row"><i class="sk" style="max-width:70%"></i></div>'];
  const retry = `<button class="link" data-do="history-retry" data-id="${esc(project.id)}">重试</button>`;
  if (h.status === 'error' && !h.ids.length) return [`<div class="hint-row">没读到会话${retry}</div>`];
  // 没开 cc101 时读不到它以前的会话：单独说明，不算出错。
  const past = pastRow(project.id, h);
  const failed = (h.failed || []).filter((x) => !(past && x === 'cc101'));
  if (!h.ids.length && !failed.length && !past) return h.archivedTotal ? archivedRows(project, h) : [`<div class="hint-row">${store.filter ? '没有符合筛选的会话' : '还没有会话'}</div>`];
  const full = state.full.has(project.id);
  const shown = full ? h.ids : h.ids.slice(0, FIRST);
  const rest = h.total ? h.total - shown.length : h.ids.length - shown.length;
  const canMore = rest > 0 || h.next;
  const rows = shown.map(sessionRow);
  if (canMore || (full && h.ids.length > FIRST)) {
    const label = h.status === 'loading' ? '正在读取' : canMore ? `展开更多${rest > 0 ? `（${rest}）` : ''}` : '收起';
    rows.push(`<button class="row sess more-row" data-do="more" data-id="${esc(project.id)}" data-key="m-${esc(project.id)}"><span class="slot"></span>${label}</button>`);
  }
  if (failed.length || h.status === 'error') rows.push(`<div class="hint-row">${failed.length ? `没读到 ${esc(failed.map((x) => store.source(x).name).join('、'))} 的会话` : '没读到更多会话'}${retry}</div>`);
  return [...rows, ...(past ? [past] : []), ...archivedRows(project, h)];
}

/** 文件夹打不开时的一行。已经从新位置加过，就只问旧的要不要移走。 */
function lostRow(p) {
  const act = (name, label) => `<button class="link" data-do="side-${name}" data-id="${esc(p.id)}">${label}</button>`;
  const moved = store.project(replaced.get(p.id));
  return `<div class="hint-row lost"><span>${MISSING[p.missing] || MISSING.gone}</span>${!moved && can('projectAdd') ? act('new-place', '从新位置添加') : ''}${can('projectRemove') ? act('remove', moved ? '移走旧的' : '移走') : ''}</div>`;
}

function projectBlock(p) {
  const open = state.found ? true : openProjects.has(p.id);
  const id = esc(p.id), text = nameOf('proj', p.id, p.name), name = esc(text);
  const child = childOf(p);
  const lead = p.missing ? icon('warn', 'c-waiting') : icon(p.worktreeOf ? 'branch' : open ? 'folder-open' : 'folder');
  const inside = [...(p.missing ? [lostRow(p)] : []), ...(open ? historyRows(p) : [])];
  const under = child ? deepen(inside) : inside;
  const head = `<div class="proj${child ? ' child' : ''}${picked('proj', p.id)}" data-proj="${id}" data-menu="proj" data-id="${id}" data-tag="${esc(p.tagId)}">`;
  if (renaming('proj', p.id, 'tree')) return [`${head}${editRow('', lead)}</div>`, ...under];
  return [`${head}
    <button class="row" data-do="proj" data-id="${id}" data-key="p-${id}" aria-expanded="${open}" title="${esc(p.path)}">${lead}<span class="cut">${name}</span>${isPicked('proj', p.id) ? CHOSEN : ''}</button>
    ${more('o', p.id, text, `<button class="icon-btn" data-do="new-in" data-id="${id}" aria-label="在${name}新建会话" title="在此新建会话">${icon('new')}</button>`)}
  </div>`, ...under];
}

/** 工作树里的行再缩进一级。 */
const deepen = (rows) => rows.map((row) => row.replace('class="', 'class="deep '));

/** 搜索时全部列出；平时工作树跟在原项目后面，可以整组收起。 */
function projectList(list) {
  if (state.found) return list.flatMap(projectBlock);
  return sorted(seen(list.filter((p) => !childOf(p)))).flatMap((p) => [...projectBlock(p), ...(foldedGroups.has(p.id) ? [] : list.filter((c) => childOf(c) && c.worktreeOf === p.id).flatMap(projectBlock))]);
}

function tagRow(t, count, open) {
  const id = esc(t.id), name = nameOf('tag', t.id, t.name);
  const head = `<div class="item-row tag-row" data-menu="tag" data-id="${id}" data-tag="${id}">`;
  if (renaming('tag', t.id, 'tree')) return `${head}${editRow('tag', tagDot(t))}</div>`;
  return `${head}<button class="row tag" data-do="tag" data-id="${id}" data-key="t-${id}" aria-expanded="${open}">${tagDot(t)}<span class="cut">${esc(name)}</span>${chevron}<span class="n" aria-label="${count} 个项目">${count}</span></button>${more('ot', t.id, name, addable() ? `<button class="icon-btn" data-do="add-menu" data-id="${id}" data-key="at-${id}" aria-haspopup="menu" aria-label="在分组${esc(name)}里添加" title="在这个分组里添加">${icon('plus')}</button>` : '')}</div>`;
}

const addable = () => can('projectAdd') || can('projectCreate') || can('projectClone');
export const canAdd = () => addable() || can('tagManage');

function emptyRows() {
  const act = (run, name, lead) => `<button class="btn" data-do="${run}">${icon(lead)}${name}</button>`;
  return [`<div class="tree-empty"><p>还没有项目</p>${can('projectAdd') ? act('add-folder', '添加文件夹', 'folder-add') : ''}${can('projectCreate') ? act('add-new', '新建项目', 'plus') : ''}${can('projectClone') ? act('add-clone', '从 Git 克隆', 'fetch') : ''}</div>`];
}

function treeRows() {
  const { query, found } = state;
  if (found?.failed) return ['<div class="hint-row" style="padding-left:8px">搜索没有成功，请重试</div>'];
  const q = query.toLowerCase();
  const tagHit = (t) => Boolean(q) && t.name.toLowerCase().includes(q);
  // 分组名、项目名和路径页面自己就能搜；会话标题要问宿主。
  const match = (p) => !found || p.name.toLowerCase().includes(q) || p.path.toLowerCase().includes(q) || tagHit(store.tags.find((t) => t.id === p.tagId) || { name: '' }) || found.projectIds.has(p.id) || hits(found).some((id) => store.session(id).projectId === p.id);
  const rows = store.tags.flatMap((t) => {
    const list = store.projects.filter((p) => p.tagId === t.id && match(p));
    const shown = found ? list : seen(list);
    // 空分组照样列出来；搜索和筛选时只留有结果的。
    if (!shown.length && !(found ? tagHit(t) : !list.length && can('tagManage') && !plainTag(t.id) && !lookSays())) return [];
    const open = found ? true : openTags.has(t.id);
    const none = () => [`<div class="hint-row">还没有项目${can('projectAdd') ? `<button class="link" data-do="add-folder" data-id="${esc(t.id)}">添加文件夹</button>` : ''}</div>`];
    return [{ id: t.id, color: tagColor(t), open, rows: [tagRow(t, list.length, open), ...(open ? (list.length ? projectList(list) : none()) : [])] }];
  });
  const says = !found && lookSays();
  const head = says ? [`<div class="look-row"><span class="cut" title="${esc(says)}">只看：${esc(says)}</span><button class="link" data-do="look-clear">清除</button></div>`] : [];
  if (rows.length) return [...head, ...rows, ...(!found && !store.projects.length && canAdd() ? emptyRows() : [])];
  if (!query && !says && canAdd()) return emptyRows();
  return [...head, `<div class="hint-row" style="padding-left:8px">${query ? '没有匹配的分组、项目或会话' : says ? '没有符合的项目' : '还没有项目'}</div>`];
}

/** 分组颜色来自宿主，只接受十六进制颜色。 */
function tagColor(tag) {
  const dark = document.documentElement.dataset.theme === 'dark';
  const color = (dark && tag.colorDark) || tag.color;
  return /^#[0-9a-f]{6}$/i.test(color) ? color : 'var(--tag-none)';
}
/** “未分组”是空心的灰点。 */
export const tagDot = (tag) => (plainTag(tag.id) ? '<i class="dot none"></i>' : `<i class="dot" style="background:${tagColor(tag)}"></i>`);

/** 每个分组一个外壳：标题吸顶、组内那条竖线都靠它；组里的行各自只换变了的。 */
function putTree(host, list) {
  putRows(host, list.map((g) => (typeof g === 'string' ? g : `<div class="grp" data-grp="${esc(g.id)}" style="--c:${g.color}"></div>`)));
  list.forEach((g, i) => {
    if (typeof g === 'string') return;
    const box = host.children[i];
    box.classList.toggle('open', g.open);
    putRows(box, g.rows);
  });
}

function agentRows() {
  const groups = runningGroups(allProjects());
  if (!groups.length) return ['<div class="hint-row" style="padding-left:8px">没有正在运行的 agent</div>'];
  return groups.flatMap((g) => (g.many && !g.open ? [foldedRow(g)] : g.sessions.map((s, i) => agentRow(s, g.many && !i && g.sessions.length))));
}

const folderName = (id) => esc(store.project(id)?.name || '其他');

/** 收起的文件夹：和普通会话行一样大，替里面的说最要紧的状态。 */
function foldedRow({ id, sessions }) {
  const at = esc(id), worst = mostUrgent(sessions), has = sessions.some((s) => s.id === state.current), unread = sessions.some((s) => s.unread);
  const first = sessions.find((s) => (s.state || 'idle') === worst);
  const says = worst === 'idle' ? `${sessions.length} 个会话` : esc(nameOf('sess', first.id, first.title));
  return `<div class="run-group${has ? ' has' : ''}${unread ? ' unread' : ''}"><button class="agent" data-do="run-group" data-id="${at}" data-key="r-${at}" aria-expanded="false" title="展开 ${folderName(id)}">
    ${statusIcon(worst)}<span class="name fold-name"><span class="cut">${folderName(id)}</span>${chevron}</span><span class="n" aria-label="${sessions.length} 个会话">${sessions.length}</span><span class="ttl"><span class="cut">${says}</span>${unread ? marks({ unread }) : ''}</span><span class="word c-${worst}">${STATUS_WORD[worst] || STATUS_WORD.idle}</span>${has ? '<span class="sr">当前会话在里面</span>' : ''}</button></div>`;
}

/** many 是同一个文件夹里有几个会话，只给第一行：文件夹名连着箭头，点它收起，点别处照常打开。 */
function agentRow(s, many = 0) {
  if (renaming('sess', s.id, 'agents')) return `<div class="agent editing">${statusIcon(s.state || 'idle')}${inputHtml()}</div>`;
  const title = nameOf('sess', s.id, s.title), at = esc(s.projectId), name = folderName(s.projectId);
  const end = canEnd(s) ? `<button class="icon-btn end" data-do="side-end" data-id="${esc(s.id)}" data-key="x-${esc(s.id)}" aria-label="结束会话：${esc(title)}" title="结束会话" tabindex="-1">${icon('x')}</button>` : '';
  const label = many ? `<span class="name fold-name"><span class="cut">${name}</span>${chevron}</span><span class="sr">${name}</span>` : `<span class="name cut">${name}</span>`;
  const fold = many ? `<button class="fold" data-do="run-group" data-id="${at}" data-key="r-${at}" aria-expanded="true" aria-label="收起 ${name}，${many} 个会话" title="收起 ${name}"><span class="cut">${name}</span>${chevron}</button>` : '';
  return `<div class="item-row agent-row${many ? ' lead' : ''}${s.unread ? ' unread' : ''}${end ? ' can-end' : ''}${s.ending ? ' ending' : ''}"${s.ending ? ' aria-busy="true"' : ''} data-menu="sess" data-id="${esc(s.id)}"><button class="agent" data-do="open" data-id="${esc(s.id)}" data-key="a-${esc(s.id)}" ${s.id === state.current ? 'aria-current="true"' : ''} title="${esc(title)}">
    ${statusIcon(s.state || 'idle')}${label}<span class="who">${esc(store.source(s.source).name)}</span><span class="ttl"><span class="cut">${esc(title)}</span>${marks(s)}</span><span class="word c-${s.ending ? 'idle' : s.state || 'idle'}">${s.ending ? '正在关闭' : STATUS_WORD[s.state] || STATUS_WORD.idle}</span></button>${fold}${s.ending ? '' : more('oa', s.id, title, end)}</div>`;
}

const drawn = new Map();
function put(el, html) {
  if (drawn.get(el) === html) return;
  drawn.set(el, html);
  el.innerHTML = html;
}

export function render() {
  const key = document.activeElement?.dataset?.key;
  const spot = [...$('#agents').children].indexOf(document.activeElement?.closest?.('#agents > *'));
  const treeRow = () => [...document.querySelectorAll('#tree [data-menu=sess]')];
  const treeSpot = treeRow().indexOf(document.activeElement?.closest?.('#tree [data-menu=sess]'));
  prunePicked();
  put($('#pickBar'), pickBar());
  $('#pickBar').hidden = !$('#pickBar').firstChild;
  $('#addBtn').hidden = !canAdd();
  $('#lookBtn').setAttribute('aria-pressed', String(Boolean(lookSays())));
  if (!state.still && !held('tree')) putTree($('#tree'), treeRows());
  if (!held('agents')) putRows($('#agents'), agentRows());
  const waiting = store.live.filter((id) => store.session(id).state === 'waiting').length;
  put($('#waitCount'), waiting ? `<span class="c-waiting">${waiting} 个等你确认</span>` : '');
  if (key && document.activeElement?.dataset?.key !== key) focusOn(document.querySelector(`[data-key="${CSS.escape(key)}"]`), { preventScroll: true });
  // 焦点所在的那一行没了（刚结束或刚归档），交给顶上来的那一行。
  if (treeSpot >= 0 && document.activeElement === document.body) passFocus((treeRow()[treeSpot] || treeRow().at(-1))?.querySelector('button'));
  if (spot >= 0 && document.activeElement === document.body) passFocus(($('#agents').children[spot] || $('#agents').lastElementChild)?.querySelector('button'));
}
