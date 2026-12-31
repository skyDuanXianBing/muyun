// 项目的增删：添加文件夹、新建、克隆、移走与撤销、从新位置添加。文件都由宿主处理，这里不碰硬盘上的内容。
import { call, on } from '../bridge/index.js';
import { ask, form } from '../dialog.js';
import { explain } from '../errors.js';
import { $, esc, icon, toast } from '../lib/dom.js';
import { baseName, when } from '../lib/format.js';
import { item } from '../menu.js';
import { store } from '../store.js';
import { can, realTags, run, runningIn, tagParam, whenProject } from './host.js';
import { reveal, setReplaced } from './index.js';
import { dropNote, note } from './notes.js';

let go = { start() {}, left() {}, here: () => () => true };
const clones = new Map(); // jobId → {values, stay}

export function initProjects(given) {
  go = given;
  on('clone.state', onClone);
  store.clones.forEach(onClone);
}

/** 在左栏里找到它，并进到它的新会话页。 */
async function enter(projectId) {
  if (!await whenProject(projectId)) return;
  reveal(projectId);
  go.start(projectId);
}

/* ---------- 添加已有的文件夹 ---------- */
export async function addFolder(tagId) {
  const reply = await run('folder.pick', { purpose: 'add' });
  if (reply?.folders?.length) await admit(reply.folders, tagId);
}

/** 从访达拖进来。宿主只给刚才那次拖放里的文件夹。 */
export async function dropFolders(tagId) {
  const reply = await run('folder.dropped', {});
  if (!reply) return;
  if (reply.folders.length) await admit(reply.folders, tagId); else toast('只能把文件夹拖进左栏');
}

async function admit(folders, tagId) {
  const items = await add(folders.map((f) => f.path), tagId);
  if (!items) return;
  const nameOf = (path) => folders.find((f) => f.path === path)?.name || path;
  const good = items.filter((x) => x.projectId);
  const bad = items.filter((x) => x.code);
  const old = good.filter((x) => x.existed);
  const first = good.find((x) => !x.existed) || good[0];
  if (first) await enter(first.projectId);
  if (bad.length) await ask({ title: bad.length === 1 ? '有 1 个文件夹没有加上' : `有 ${bad.length} 个文件夹没有加上`, list: bad.map((x) => `${nameOf(x.path)}：${explain(x, 'side')}`), action: '知道了', cancel: '关闭' });
  else if (old.length) toast(good.length === 1 ? '它已经在左栏里了' : old.length === good.length ? '这些都已经在左栏里了' : `添加了 ${good.length - old.length} 个，另外 ${old.length} 个本来就在`);
  else if (good.length > 1) toast(`添加了 ${good.length} 个项目`);
  if (items.length === 1 && first && !first.existed && !folders[0].git) lookInside(folders[0], first.projectId, tagId);
}

async function add(paths, tagId) {
  const reply = await run('project.add', { paths, ...tagParam(tagId) });
  return reply?.items || null;
}

/* ---------- 里面还有很多项目 ---------- */
let scans = 0;
/** 文件夹本身已经加好了，这里只是顺便看看里面有没有别的项目，不耽误使用。 */
async function lookInside(folder, projectId, tagId) {
  if (!can('folderScan')) return;
  const scanId = `scan-${++scans}-${Date.now()}`, id = `inside-${projectId}`;
  const slow = setTimeout(() => note(id, { text: `正在看“${folder.name}”里有没有别的项目`, actions: [{ label: '停止', run: () => run('folder.scanStop', { scanId }) }], closable: false }), 500);
  let found = null;
  try { found = await call('folder.scan', { path: folder.path, scanId }); } catch { /* 找不到也不影响已经加好的 */ }
  clearTimeout(slow);
  dropNote(id);
  if (!found || found.items.length < 2 || !store.project(projectId)) return;
  const n = found.items.length;
  note(id, { text: `“${folder.name}”里${found.truncated ? '至少' : ''}有 ${n} 个项目`, actions: [{ label: '分别添加', run: () => { dropNote(id); chooseInside(folder, projectId, tagId, found); } }] });
}

async function chooseInside(folder, projectId, tagId, { items, truncated }) {
  const free = items.filter((f) => !f.projectId);
  if (!free.length) { toast('这些都已经在左栏里了'); return; }
  let good = [], tried = 0;
  const { box, done } = form({
    title: `添加“${folder.name}”里的项目`, action: '添加', busy: '正在添加', text: truncated ? '文件夹太多，只列出先找到的。' : '',
    html: `<label class="check all"><input type="checkbox" checked>全选（${free.length}）</label><div class="checks">${free.map((f) => `<label class="check"><input type="checkbox" name="${esc(f.path)}" checked>${icon('folder')}<span class="cut" title="${esc(f.path)}">${esc(f.path.startsWith(`${folder.path}/`) ? f.path.slice(folder.path.length + 1) : f.path)}</span></label>`).join('')}</div>
      ${can('projectRemove') ? `<label class="check"><input type="checkbox" id="dropParent" checked>不再单独显示“${esc(folder.name)}”</label>` : ''}`,
    async submit(_, dialog) {
      const paths = [...dialog.querySelectorAll('.checks input:checked')].map((x) => x.name);
      if (!paths.length) return '还没有选。';
      const without = $('#dropParent', dialog)?.checked;
      let reply;
      try { reply = await call('project.add', { paths, ...tagParam(tagId) }); } catch (err) { return explain(err, 'side'); }
      good = reply.items.filter((x) => x.projectId);
      tried = paths.length;
      if (!good.length) return explain(reply.items[0], 'side');
      // 刚加的父文件夹里已经开了会话就留着。
      const parent = without && !runningIn([projectId]).length && store.project(projectId);
      if (parent) await run('project.remove', { projectIds: [projectId], confirm: true });
      return null;
    },
  });
  const all = $('.all input', box), each = [...box.querySelectorAll('.checks input')];
  all.addEventListener('change', () => each.forEach((x) => { x.checked = all.checked; }));
  box.querySelector('.checks').addEventListener('change', () => { const n = each.filter((x) => x.checked).length; all.checked = n === each.length; all.indeterminate = n > 0 && n < each.length; });
  if (!await done) return;
  await enter(good[0].projectId);
  toast(good.length < tried ? `添加了 ${good.length} 个，${tried - good.length} 个没有加上` : `添加了 ${good.length} 个项目`);
}

/* ---------- 新建与克隆 ---------- */
const groupField = (tagId) => (realTags().length ? `<label class="field"><span>分组</span><select name="tagId"><option value="">未分组</option>${realTags().map((t) => `<option value="${esc(t.id)}"${t.id === tagId ? ' selected' : ''}>${esc(t.name)}</option>`).join('')}</select></label>` : '');
const placeField = '<div class="field"><span id="placeName">放在</span><div class="place"><input name="parent" type="text" readonly aria-labelledby="placeName" placeholder="选择一个文件夹"><button type="button" class="btn" id="placePick">选择</button></div></div>';

/** 位置默认是上次用的，没有就问宿主。 */
async function bindPlace(box, given) {
  const input = $('[name=parent]', box);
  $('#placePick', box).addEventListener('click', async () => {
    const reply = await run('folder.pick', { purpose: 'parent', ...(input.value ? { start: input.value } : {}) });
    if (!reply?.folders?.[0]) return;
    input.value = reply.folders[0].path;
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  if (given || store.prefs.projectParent) { input.value = given || store.prefs.projectParent; return; }
  try { const { path } = await call('folder.home'); input.value ||= path || ''; } catch { /* 没有默认位置就由用户选 */ }
}

export async function newProject(tagId) {
  let made;
  const { box, done } = form({
    title: '新建项目', action: '新建', busy: '正在新建',
    html: `<label class="field"><span>名字</span><input name="name" type="text" maxlength="120" autocomplete="off" spellcheck="false" placeholder="也会是文件夹的名字"></label>${placeField}${groupField(tagId)}<label class="check"><input type="checkbox" name="git" checked>同时建一个 Git 仓库</label>`,
    async submit(v) {
      if (!v.name.trim()) return '请先起个名字。';
      if (!v.parent) return '请选择放在哪里。';
      try {
        ({ projectId: made } = await call('project.create', { name: v.name.trim(), parent: v.parent, ...(v.git ? { git: true } : {}), ...tagParam(v.tagId) }));
        store.setPref({ projectParent: v.parent });
        return null;
      } catch (err) { return explain(err, 'project'); }
    },
  });
  box.querySelector('[name=name]').focus();
  await bindPlace(box);
  if (await done) await enter(made); // 弹窗关掉以后才能把焦点放进输入框
}

/** 从地址里猜文件夹名：最后一段去掉 .git。 */
export const nameFromUrl = (url) => (/([^/:\s]+?)(?:\.git)?\/*$/.exec(url.trim().replace(/[?#].*$/, ''))?.[1] || '').replace(/^\.+/, '');
const hasPassword = (url) => /^[a-z+]+:\/\/[^/@\s]*:[^/@\s]*@/i.test(url.trim());

export async function cloneProject(tagId, given = {}) {
  const { box } = form({
    title: '从 Git 克隆', action: '开始克隆', busy: '正在开始',
    html: `<label class="field"><span>Git 地址</span><input name="url" type="text" maxlength="2000" autocomplete="off" spellcheck="false" value="${esc(given.url || '')}" placeholder="https:// 或 git@ 开头"></label><label class="field"><span>文件夹名</span><input name="name" type="text" maxlength="120" autocomplete="off" spellcheck="false" value="${esc(given.name || '')}"></label>${placeField}${groupField(given.tagId || tagId)}`,
    async submit(v) {
      const values = { url: v.url.trim(), name: v.name.trim(), parent: v.parent, tagId: v.tagId };
      if (!values.url) return '请填写 Git 地址。';
      if (hasPassword(values.url)) return explain({ code: 'url_has_password' }, 'project');
      if (!values.name) return '请填写文件夹名。';
      if (!values.parent) return '请选择放在哪里。';
      try {
        const stay = go.here();
        const { jobId } = await call('clone.start', { url: values.url, name: values.name, parent: values.parent, ...tagParam(values.tagId) });
        store.setPref({ projectParent: values.parent });
        const early = clones.get(jobId)?.last;
        clones.set(jobId, { values, stay });
        onClone(early || { jobId, name: values.name, state: 'running' });
        return null;
      } catch (err) { return explain(err, 'project'); }
    },
  });
  const url = box.querySelector('[name=url]'), name = box.querySelector('[name=name]');
  let own = Boolean(given.name);
  name.addEventListener('input', () => { own = Boolean(name.value); });
  url.addEventListener('input', () => { if (!own) name.value = nameFromUrl(url.value); });
  url.focus();
  await bindPlace(box, given.parent);
}

function onClone(s) {
  const id = `clone-${s.jobId}`;
  const job = clones.get(s.jobId) || {};
  if (s.state === 'running') {
    if (!job.values) clones.set(s.jobId, { ...job, last: s });
    note(id, { text: `正在克隆 ${s.name}${s.phase ? `：${s.phase}` : ''}${s.percent === undefined ? '' : ` ${Math.round(s.percent)}%`}`, percent: s.percent ?? 0, closable: false, actions: [{ label: '取消', run: () => run('clone.cancel', { jobId: s.jobId }) }] });
    return;
  }
  // 事件可能比 clone.start 的回复先到，等表单那边登记后再处理。
  if (!job.values && !store.clones.some((c) => c.jobId === s.jobId)) { clones.set(s.jobId, { last: s }); return; }
  clones.delete(s.jobId);
  if (s.state === 'done') {
    if (job.stay?.()) { dropNote(id); enter(s.projectId); } else note(id, { text: `${s.name} 已经克隆好`, actions: [{ label: '打开', run: () => { dropNote(id); enter(s.projectId); } }] });
  } else if (s.state === 'cancelled') { dropNote(id); toast('已取消克隆'); } else {
    note(id, { text: `没有克隆成 ${s.name}。${explain(s, 'project')}`, bad: true, actions: job.values ? [{ label: '再试一次', run: () => { dropNote(id); cloneProject('', job.values); } }] : [] });
  }
}

/* ---------- 移走 ---------- */
/** 从左栏移走，文件不动。只有一个又没有会话在跑时不打断，直接给撤销。 */
export async function removeProjects(ids) {
  const names = ids.map((id) => store.project(id).name);
  const busy = runningIn(ids);
  const one = ids.length === 1;
  if (busy.length || !one) {
    const text = `只是从左栏移走，文件和会话记录都不会删除，之后可以撤销。${busy.length ? `有 ${busy.length} 个会话正在运行，会一起停止：` : ''}`;
    if (!await ask({ title: one ? `移走“${names[0]}”？` : `移走 ${ids.length} 个项目？`, text, list: busy.length ? busy.map((s) => (one ? s.title : `${store.project(s.projectId).name}：${s.title}`)) : names, action: '移走', danger: true })) return;
  }
  const reply = await run('project.remove', { projectIds: ids, confirm: true });
  if (!reply) return;
  const failed = new Set((reply.failed || []).map((f) => f.projectId));
  const gone = ids.filter((id) => !failed.has(id));
  if (gone.length) {
    go.left(gone);
    note('removed', { text: gone.length === 1 ? `已移走“${names[ids.indexOf(gone[0])]}”` : `已移走 ${gone.length} 个项目`, seconds: 60, actions: [{ label: '撤销', run: () => { dropNote('removed'); restore({ undoId: reply.undoId }); } }] });
  }
  if (failed.size) toast(`${failed.size} 个没有移走：${explain(reply.failed[0], 'side')}`);
}

export async function restore(what) {
  const reply = await run('project.restore', what);
  if (!reply) return;
  const back = reply.items.filter((x) => x.projectId), bad = reply.items.filter((x) => x.code);
  if (back.length) await enter(back[0].projectId);
  if (bad.length) toast(`${bad.length} 个没有放回来：${explain(bad[0], 'side')}`);
}

export async function removedMenu() {
  try {
    const { items } = await call('project.removed', { limit: 12 });
    return items.length ? items.map((x) => item({ run: 'put-back', id: x.path, lead: icon('folder'), label: x.name, note: `${when(x.removedAt)} · ${x.path}` })).join('') : '<div class="none">没有最近移走的项目</div>';
  } catch (err) { return `<div class="none">${esc(explain(err, 'side'))}</div>`; }
}

/* ---------- 文件夹打不开 ---------- */
/** 项目的位置改不了，就从新位置另加一个：放进同一个分组，改过的名字带过去。旧的留着，由用户决定移不移走。 */
export async function addFromNewPlace(id) {
  const old = store.project(id);
  const folders = (await run('folder.pick', { purpose: 'add' }))?.folders || [];
  if (!folders.length || !old) return;
  if (folders.length > 1) { toast('请只选一个文件夹'); return; }
  const [item] = await add([folders[0].path], old.tagId) || [];
  if (!item) return;
  if (!item.projectId) { toast(explain(item, 'side')); return; }
  if (item.projectId === id) { toast('选的还是原来的位置'); return; }
  const named = old.name !== baseName(old.path) && !item.existed && can('projectRename');
  if (named) await run('project.rename', { projectId: item.projectId, name: old.name });
  await enter(item.projectId);
  setReplaced(id, item.projectId);
  toast(item.existed ? '这个位置已经在左栏里了，旧的还留着' : '已从新位置添加，旧的还留着');
}
