// 左栏的菜单：右键和“更多”按钮用的是同一份。能力没开的动作不出现。
import { call } from '../bridge/index.js';
import { ask } from '../dialog.js';
import { explain } from '../errors.js';
import { baseName } from '../lib/format.js';
import { $, esc, icon, toast } from '../lib/dom.js';
import { cap, closeMenu, inMenu, item, menuOpener, openMenu, rule } from '../menu.js';
import { store } from '../store.js';
import { can, canEnd, plainTag, realTags, run, runningIn, whenProject } from './host.js';
import { groupFolded, openAllProjects, openAllTags, reveal, setGroupFolded, tagDot, topProjects } from './index.js';
import { clearLook, look, lookMenu, pickLook } from './look.js';
import { dropNote, note } from './notes.js';
import { addFolder, addFromNewPlace, cloneProject, newProject, removeProjects, removedMenu, restore } from './projects.js';
import { beginRename } from './rename.js';
import { clearPicked, isPicked, pickedIds, pickedKind } from './select.js';
import { createTag, deleteTag, groupMenu, moveTag, recolor, recolorMenu, stepTag } from './tags.js';

const opens = (app) => Array.isArray(store.capabilities.openIn) && store.capabilities.openIn.includes(app);
const childrenOf = (id) => store.projects.filter((p) => p.worktreeOf === id);
const act = (name, id, label, lead, extra) => item({ run: `side-${name}`, id, label, lead: icon(lead), ...extra });
/** 去掉空的组，组和组之间画线。 */
const groups = (...list) => list.map((g) => g.filter(Boolean).join('')).filter(Boolean).join(rule);

/* ---------- 内容 ---------- */
const add = (run, id, label, lead, extra) => item({ run, id, label, lead: icon(lead), ...extra });
const addItems = (tagId, keys) => [can('projectAdd') && add('add-folder', tagId, '添加文件夹', 'folder-add', keys && { keys: '⌘O' }), can('projectCreate') && add('add-new', tagId, '新建项目', 'plus'), can('projectClone') && add('add-clone', tagId, '从 Git 克隆', 'fetch')];

function tagMenu(id) {
  const real = !plainTag(id), ids = realTags().map((t) => t.id), at = ids.indexOf(id);
  const manage = can('tagManage') && real;
  return { submenus: { recolor: () => recolorMenu(id) }, html: groups(
    addItems(id),
    [can('tagRename') && real && act('rename', id, '重命名', 'edit'), manage && item({ sub: 'recolor', lead: icon('dot'), label: '换颜色' }),
      manage && at > 0 && act('tag-up', id, '上移', 'up'), manage && at < ids.length - 1 && act('tag-down', id, '下移', 'down')],
    [act('open-projects', id, '展开里面的项目', 'expand'), act('fold-projects', id, '收起里面的项目', 'shrink')],
    [act('open-tags', id, '展开全部分组', 'expand'), act('fold-tags', id, '收起全部分组', 'shrink')],
    [manage && act('tag-delete', id, '删除分组', 'trash', { danger: true })],
  ) };
}

/** ＋ 的菜单。tagId 有值时加到这个分组里，还能在里面的项目新建会话。 */
export function openAddMenu(anchor, tagId = '', at = null) {
  const inside = tagId ? store.projects.filter((p) => p.tagId === tagId && !p.missing) : [];
  const html = groups(
    [tagId && can('create') && inside.length && item({ sub: 'start', lead: icon('new'), label: '新会话' })],
    addItems(tagId, !tagId),
    [!tagId && can('tagManage') && add('add-tag', '', '新建分组', 'dot')],
    [!tagId && can('projectRemove') && item({ sub: 'removed', lead: icon('clock'), label: '最近移走的' }), !tagId && can('sessionHide') && add('hidden-sessions', '', '从列表移除的会话', 'hide')],
  );
  if (!html) return;
  openMenu(anchor, html, { at, align: at ? 'start' : 'end', label: tagId ? '在这个分组里添加' : '添加', submenus: { removed: removedMenu, start: () => inside.map((p) => item({ run: 'side-new', id: p.id, lead: icon('folder'), label: p.name })).join('') } });
}

/** 选中几个以后的菜单，和底部操作条做同样的事。 */
function pickedMenu() {
  const n = pickedIds().length;
  if (pickedKind() === 'proj') return { submenus: { group: () => groupMenu('pick-group') }, html: groups([can('projectBatch') && item({ sub: 'group', lead: icon('dot'), label: '移到分组' })], [can('projectRemove') && item({ run: 'pick-remove', lead: icon('x'), label: `移走这 ${n} 个项目`, danger: true })]) };
  const mark = (to, label, lead) => item({ run: 'pick-mark', to, label, lead: icon(lead) });
  return { html: groups([mark('pinned:1', '置顶', 'pin'), mark('pinned:0', '取消置顶', 'pin')], [mark('unread:1', '标为未读', 'dot'), mark('unread:0', '标为已读', 'dot')], [item({ run: 'pick-archive', lead: icon('archive'), label: '归档' }), can('sessionHide') && item({ run: 'pick-hide', lead: icon('hide'), label: '从列表移除' })]) };
}

function colorMenu(p) {
  if (can('tagManage')) return groupMenu('side-color', p.id, p.tagId);
  const list = store.palette || store.tags;
  return `${list.map((t) => item({ run: 'side-color', id: p.id, to: t.id, lead: tagDot(t), label: t.name, checked: t.id === p.tagId })).join('')}${store.palette ? rule + item({ run: 'side-color', id: p.id, to: '', lead: '<i class="dot off"></i>', label: '不要颜色', checked: plainTag(p.tagId) }) : ''}`;
}

async function worktreeMenu(p) {
  const create = act('wt-new', p.id, '新建工作树', 'plus');
  try {
    const { items } = await call('worktree.list', { projectId: p.id });
    const rest = items.filter((w) => w.path !== p.path);
    return create + rule + (rest.length ? cap('已有的工作树') + rest.map((w) => item({ run: 'side-wt-open', id: p.id, to: w.path, lead: icon('branch'), label: w.branch || baseName(w.path), note: w.projectId ? '已经打开' : baseName(w.path) })).join('') : '<div class="none">还没有别的工作树</div>');
  } catch (err) { return `${create}${rule}<div class="none">${esc(explain(err, 'side'))}</div>`; }
}

function projectMenu(id) {
  const p = store.project(id);
  const peers = topProjects(p.tagId).map((x) => x.id);
  const at = peers.indexOf(id);
  const kids = childrenOf(id).length;
  const folded = groupFolded(id);
  const ordered = can('projectOrder') && look().sort === 'manual';
  const leave = can('projectRemove');
  return {
    submenus: { color: () => colorMenu(p), worktree: () => worktreeMenu(p) },
    html: groups(
      [can('create') && act('new', id, '在这里新建会话', 'new'), act('folder', id, '打开文件夹', 'folder-open'), can('changes') && p.git !== false && act('changes', id, '看没提交的改动', 'diff'),
        opens('vscode') && act('open-in', id, '用 VS Code 打开', 'code', { to: 'vscode' }), opens('finder') && act('open-in', id, '在访达中显示', 'out', { to: 'finder' }),
        can('projectTab') && act('tab', id, '新建终端标签页', 'term')],
      [can('projectRename') && act('rename', id, '重命名', 'edit'),
        can('moveProject') && item({ sub: 'color', lead: icon('dot'), label: '分组' }),
        can('worktrees') && p.git && !p.worktreeOf && item({ sub: 'worktree', lead: icon('branch'), label: '工作树' }),
        kids && act('group', id, folded ? `展开工作树（${kids}）` : '收起工作树', folded ? 'expand' : 'shrink'),
        ordered && at > 0 && act('up', id, '上移', 'up'), ordered && at >= 0 && at < peers.length - 1 && act('down', id, '下移', 'down')],
      [act('path', id, '复制项目路径', 'copy')],
      [p.missing && can('projectAdd') && act('new-place', id, '从新位置添加', 'folder-add')],
      [leave && act('remove', id, kids ? '只移走这个项目' : '从左栏移走', 'x', { danger: true }), leave && kids && act('remove', id, '连同工作树一起移走', 'x', { danger: true, to: 'group' }),
        !leave && can('projectClose') && act('close', id, kids ? '只关闭这个项目' : '关闭项目', 'x', { danger: true }),
        !leave && can('projectClose') && kids && act('close', id, '连同工作树一起关闭', 'x', { danger: true, to: 'group' }),
        can('worktrees') && p.worktreeOf && act('wt-remove', id, '删除工作树', 'trash', { danger: true })],
    ),
  };
}

function sessionMenu(id) {
  const s = store.session(id);
  const marks = can('sessionMarks') && !s.provisional;
  return { html: groups(
    [act('chat', id, '打开聊天', 'read'), s.live && act('term', id, '打开终端', 'term'), can('sessionWindow') && act('window', id, '在单独窗口打开', 'window')],
    [can('sessionRename') && !s.provisional && act('rename', id, '重命名', 'edit'),
      marks && act('mark', id, s.pinned ? '取消置顶' : '置顶', 'pin', { to: 'pinned' }),
      marks && act('mark', id, s.unread ? '标为已读' : '标为未读', 'dot', { to: 'unread' }),
      marks && !s.ending && (s.archived ? act('unarchive', id, '取消归档', 'undo') : act('archive', id, '归档', 'archive'))],
    [can('sessionRef') && act('ref', id, '复制工作目录', 'copy', { to: 'path' }), can('sessionRef') && !s.provisional && act('ref', id, '复制会话编号', 'copy', { to: 'nativeId' })],
    [!s.live && !s.provisional && can('sessionHide') && act('hide', id, '从列表移除', 'hide'), canEnd(s) && act('end', id, '结束会话', 'x', { danger: true })],
  ) };
}

const MENUS = { tag: tagMenu, proj: projectMenu, sess: sessionMenu };
let area = 'tree'; // 菜单是从哪一块打开的，改名时在同一处改

/** box 是带 data-menu 的那一行；at 是右键的位置，不传就贴着“更多”按钮。 */
export function openSideMenu(box, at = null) {
  const { menu, id } = box.dataset;
  const button = $('[data-do=menu]', box) || $('[data-name]', box);
  if (!button) return;
  area = box.closest('#agents') ? 'agents' : box.closest('#tree') ? 'tree' : 'page';
  const many = area !== 'page' && isPicked(menu, id) && pickedIds().length > 1;
  const { html, submenus } = many ? pickedMenu() : MENUS[menu](id);
  openMenu(button, html, { at, submenus, label: many ? '选中项的菜单' : `${button.dataset.name}的菜单` });
}

/* ---------- 动作 ---------- */
/** 从哪边点的：“最近的会话”里的按钮或它的右键菜单算 page，其余算 side。 */
const sideOf = (el) => (el.closest('#recent') || (inMenu(el) && area === 'page') ? 'page' : 'side');
const NAMES = {
  tag: { value: (id) => store.tags.find((t) => t.id === id)?.name, save: (id, name) => run('tag.rename', { tagId: id, name }) },
  proj: { value: (id) => store.project(id)?.name, save: (id, name) => run('project.rename', { projectId: id, name }) },
  sess: { value: (id) => store.session(id)?.title, save: (id, title) => run('session.rename', { sessionId: id, title }) },
};
const kindOf = (id) => (store.session(id) ? 'sess' : store.project(id) ? 'proj' : 'tag');

export async function rename(kind, id, where = area) {
  const { value, save } = NAMES[kind];
  const now = value(id);
  if (now === undefined || beginRename(kind, id, where, now, (text) => save(id, text))) return;
  // 这一行现在不在左栏里，改用弹窗。
  const text = await ask({ title: '重命名', action: '保存', input: { label: '名字', value: now, placeholder: '留空恢复原名', optional: true } });
  if (text !== null && text !== now) save(id, text);
}

/** go：{start(projectId), session(id, view), folder(projectId), changes(projectId), window(sessionId), end(sessionId), archive(sessionIds, 从哪边点的), unarchive(同上), hidden() 从列表移除的会话, copy(text), left(projectIds)}，由入口提供。 */
export function sideActions(go) {
  const project = async (reply) => { if (reply?.projectId && await whenProject(reply.projectId)) { reveal(reply.projectId); go.start(reply.projectId); } };
  async function move(id, step) {
    const peers = topProjects(store.project(id).tagId).map((p) => p.id);
    const at = peers.indexOf(id);
    const before = step < 0 ? peers[at - 1] : peers[at + 2] ?? null;
    if (await run('project.move', { projectId: id, before })) $(`[data-key="p-${CSS.escape(id)}"]`)?.focus();
  }
  const list = {
    rename: (id) => rename(kindOf(id), id),
    'tag-up': (id) => stepTag(id, -1),
    'tag-down': (id) => stepTag(id, 1),
    'tag-delete': (id) => deleteTag(id),
    recolor: (id, to) => recolor(id, to),
    'open-projects': (id) => openAllProjects(id, true),
    'fold-projects': (id) => openAllProjects(id, false),
    'open-tags': () => openAllTags(true),
    'fold-tags': () => openAllTags(false),

    new: (id) => go.start(id),
    folder: (id) => go.folder(id),
    changes: (id) => go.changes(id),
    'open-in': (id, app) => run('project.openIn', { projectId: id, app }),
    tab: async (id) => { if (await run('project.newTab', { projectId: id })) toast('已在 Herdr 里新建终端标签页'); },
    color: async (id, to) => {
      const tagId = to === '+' ? await createTag() : to;
      if (tagId === null || tagId === store.project(id).tagId) return;
      if (await run('project.move', { projectId: id, tagId: tagId || null })) reveal(id, false);
    },
    remove: (id, group) => removeProjects([id, ...(group ? childrenOf(id).map((p) => p.id) : [])]),
    'new-place': (id) => addFromNewPlace(id),
    group: (id) => setGroupFolded(id, !groupFolded(id)),
    up: (id) => move(id, -1),
    down: (id) => move(id, 1),
    path: (id) => go.copy(store.project(id).path),
    close: async (id, group) => {
      const ids = [id, ...(group ? childrenOf(id).map((p) => p.id) : [])];
      const busy = runningIn(ids).map((s) => s.title);
      const text = `只是从 Herdr 里关掉，不会删除文件和会话记录。${busy.length ? '下面这些正在运行的会话会一起停止：' : ''}`;
      if (!await ask({ title: `关闭“${store.project(id).name}”${group ? '和它的工作树' : ''}？`, text, list: busy, action: '关闭项目', danger: true })) return;
      if (await run('project.close', { projectId: id, confirm: true, ...(group ? { group: true } : {}) })) go.left(ids);
    },
    'wt-new': async (id) => {
      const branch = await ask({ title: '新建工作树', text: '在单独的文件夹里取出一个分支，和现在的改动互不影响。', action: '新建', input: { label: '分支名', placeholder: '例如 fix/login' } });
      if (branch) project(await run('worktree.create', { projectId: id, branch }));
    },
    'wt-open': async (id, path) => project(await run('worktree.open', { projectId: id, path })),
    'wt-remove': async (id) => {
      const p = store.project(id);
      if (!await ask({ title: `删除工作树“${p.name}”？`, text: `会删除文件夹 ${p.path}。分支和已提交的内容不受影响。`, list: runningIn([id]).map((s) => `会停止：${s.title}`), action: '删除', danger: true })) return;
      try { await call('worktree.remove', { projectId: id, confirm: true }); } catch (err) {
        if (err.code !== 'worktree_dirty') { toast(explain(err, 'side')); return; }
        const n = err.changed ? `${err.changed} 个文件` : '一些内容';
        if (!await ask({ title: '里面有没提交的改动', text: `${n}还没有提交，删除后找不回来。`, action: '仍然删除', danger: true })) return;
        if (!await run('worktree.remove', { projectId: id, confirm: true, force: true })) return;
      }
      go.left([id]);
    },

    chat: (id) => go.session(id, 'chat'),
    term: (id) => go.session(id, 'term'),
    window: (id) => go.window(id),
    mark: async (id, key) => {
      const on = !store.session(id)[key];
      try { await store.mark(id, { [key]: on }); } catch (err) { toast(explain(err, 'side')); }
    },
    hide: (id) => hide([id]),
    ref: async (id, key) => {
      const ref = await run('session.ref', { sessionId: id });
      if (!ref) return;
      if (ref[key]) go.copy(ref[key]); else toast(key === 'path' ? '不知道它的工作目录' : '它还没有编号');
    },
    archive: (id, _, el) => go.archive([id], sideOf(el)),
    unarchive: (id, _, el) => go.unarchive([id], sideOf(el)),
    end: (id) => go.end(id),
  };
  const marked = async (change, done) => {
    const ids = pickedIds();
    try { const failed = await store.markMany(ids, change); clearPicked(); toast(failed.length ? `${failed.length} 个没有改成` : done(ids.length)); } catch (err) { toast(explain(err, 'side')); }
  };
  const extra = {
    'add-menu': (id, el) => openAddMenu(el, id),
    'add-folder': (id) => { closeMenu(true); if (can('projectAdd')) addFolder(id); },
    'add-new': (id) => { closeMenu(true); if (can('projectCreate')) newProject(id); },
    'add-clone': (id) => { closeMenu(true); if (can('projectClone')) cloneProject(id); },
    'add-tag': () => { closeMenu(true); if (can('tagManage')) createTag(); },
    'hidden-sessions': () => { closeMenu(true); go.hidden(); },
    'put-back': (path) => { closeMenu(true); restore({ path }); },
    look: (_, el) => openMenu(el, lookMenu(), { align: 'end', label: '排序和筛选' }),
    // 可以接着改别的条件，菜单不关。
    'look-set': (_, el) => { const { to } = el.dataset, opener = menuOpener(); pickLook(to); closeMenu(); openMenu(opener, lookMenu(), { align: 'end', label: '排序和筛选' }); $(`#pop [data-to="${CSS.escape(to)}"]`)?.focus(); },
    'look-clear': () => { closeMenu(true); clearLook(); },
    'pick-clear': () => clearPicked(),
    'pick-move': (_, el) => openMenu(el, groupMenu('pick-group'), { up: true, align: 'end', label: '移到分组' }),
    'pick-group': async (_, el) => {
      const ids = pickedIds();
      closeMenu(true);
      const tagId = el.dataset.to === '+' ? await createTag() : el.dataset.to;
      if (tagId === null) return;
      if (await moveMany(ids, tagId)) clearPicked();
    },
    'pick-remove': () => { closeMenu(true); removeProjects(pickedIds()); },
    'pick-archive': () => { const ids = pickedIds(); closeMenu(true); clearPicked(); go.archive(ids, 'side'); },
    'pick-hide': () => { closeMenu(true); hide(pickedIds()); },
    'pick-more': (_, el) => openMenu(el, pickedMenu().html, { up: true, align: 'end', label: '更多' }),
    'pick-mark': (_, el) => { const [key, on] = el.dataset.to.split(':'); closeMenu(true); marked({ [key]: on === '1' }, (n) => `已更新 ${n} 个会话`); },
  };
  // 改名要把焦点放进输入框，其余动作先把焦点还给原来的按钮。
  return { ...extra, ...Object.fromEntries(Object.entries(list).map(([name, fn]) => [`side-${name}`, (id, el) => { const { to } = el.dataset; closeMenu(name !== 'rename'); fn(id, to, el); }])) };
}

/** 从列表移除，只是牧云不显示。正在运行的留着，免得找不到它。 */
async function hide(ids) {
  const live = ids.filter((id) => store.session(id)?.live);
  const rest = ids.filter((id) => !live.includes(id));
  if (!rest.length) { toast('正在运行的会话不能从列表移除'); return; }
  const change = async (list, on) => {
    if (list.length === 1) { await store.mark(list[0], { hidden: on }); return 0; }
    return (await store.markMany(list, { hidden: on })).length;
  };
  try {
    const title = store.session(rest[0]).title;
    const failed = await change(rest, true);
    clearPicked();
    note('hidden', { text: `${rest.length === 1 ? `已从列表移除“${title}”` : `已从列表移除 ${rest.length - failed} 个会话`}${live.length ? `，正在运行的 ${live.length} 个还在` : ''}`, seconds: 60, actions: [{ label: '撤销', run: async () => { dropNote('hidden'); try { await change(rest, false); } catch (err) { toast(explain(err, 'side')); } } }] });
  } catch (err) { toast(explain(err, 'side')); }
}

async function moveMany(ids, tagId) {
  if (ids.length === 1) return run('project.move', { projectId: ids[0], tagId: tagId && !plainTag(tagId) ? tagId : null });
  return run('project.moveMany', { projectIds: ids, tagId: tagId && !plainTag(tagId) ? tagId : null });
}

/** 拖动结束。kind 是 tag 时排分组；ids 有好几个时一起换分组。 */
export async function dropped({ kind, id, ids, tagId, before }) {
  if (kind === 'tag') { moveTag(id, before); return; }
  if (ids) { if (await (before === undefined ? moveMany(ids, tagId) : run('project.moveMany', { projectIds: ids, before }))) { clearPicked(); reveal(ids[0], false); } return; }
  const ok = await run('project.move', { projectId: id, ...(tagId === undefined ? {} : { tagId: plainTag(tagId) ? null : tagId }), ...(before === undefined ? {} : { before }) });
  if (ok) reveal(id, false);
}
