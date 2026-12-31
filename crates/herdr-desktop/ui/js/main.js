// 入口：建立连接、摆放三块区域、把点击和快捷键分派出去。
import { $, chevron, esc, icon, toast } from './lib/dom.js';
import { slide } from './lib/slide.js';
import { call, connect, on, send } from './bridge/index.js';
import { APP_NAME } from './app-name.js';
import { onDraftSynced } from './chat/draft-store.js';
import { draftOf, newKey, renameDraft, writeDraft } from './chat/drafts.js';
import { openUsage } from './chat/controls.js';
import { sendKeys } from './chat/send-key.js';
import { Transcript, renameTranscript } from './chat/transcript.js';
import { ChatView } from './chat/view.js';
import { toggleSource } from './content/diagram.js';
import { commandOf, openPalette, showShortcuts } from './commands.js';
import { ask, dialogOpen, onDialogChange } from './dialog.js';
import { archive, unarchive } from './archive.js';
import { endSession } from './ending.js';
import { explain } from './errors.js';
import { cap, closeMenu, inMenu, initMenu, item, menuKeys, menuOpen, menuOpener, menuRects, onMenuChange, openMenu } from './menu.js';
import { Panel } from './panel/index.js';
import { initDrag } from './sidebar/drag.js';
import { initSplit } from './sidebar/split.js';
import { initSideWidth, layoutSide } from './sidebar/width.js';
import { openSettings } from './settings.js';
import { clearSearch, holdSidebar, initSidebar, render as renderSidebar, renameInSidebar, reveal, setCurrent, sidebarActions, visibleSessions } from './sidebar/index.js';
import { can, plainTag } from './sidebar/host.js';
import { look } from './sidebar/look.js';
import { dropped, openAddMenu, openSideMenu, rename, sideActions } from './sidebar/menus.js';
import { dropFolders, initProjects } from './sidebar/projects.js';
import { clearPicked, isPicked, pickedIds } from './sidebar/select.js';
import { StartView, forgetControls } from './start.js';
import { store } from './store.js';
import { TerminalView } from './terminal.js';
import { applySize, applyTheme } from './theme.js';
import { renameVisit, step, visit } from './trail.js';
import { initZoom, zoom } from './zoom.js';

document.title = APP_NAME;
const app = { sessionId: null, view: 'chat', body: null, panel: null };
let navigation = 0;
let pendingNavigation = null;
// Before app.init returns there is no project tree or panel. Keep only the
// most recent intent; never let a startup lookup outrank an explicit action.
function navigate(action) {
  navigation++;
  if (!app.panel) { pendingNavigation = action; return; }
  action();
}
const session = () => store.session(app.sessionId);
const solo = () => store.window.kind === 'session'; // 单独窗口：没有左栏，只看一个会话
const projectId = () => session()?.projectId || app.body?.projectId || store.projects[0]?.id;

/* ---------- 主区 ---------- */
function barHtml() {
  const s = session();
  const p = s && store.project(s.projectId);
  const title = s ? s.title : '新会话';
  return `<h1 class="cut" title="${esc(title)}">${esc(title)}</h1>${p ? `<span class="where">${icon('folder')}<span class="cut">${esc(p.name)} · ${esc(store.source(s.source).name)}</span></span>` : ''}
    <div class="ends">${s ? `<div class="seg" role="group" aria-label="查看方式"><button data-do="view" data-id="chat" aria-pressed="${app.view === 'chat'}">聊天</button><button data-do="view" data-id="term" aria-pressed="${app.view === 'term'}">终端</button></div>` : ''}${pinShown() ? `<button class="icon-btn" data-do="pin" aria-pressed="${Boolean(store.window.pinned)}" aria-label="窗口保持在最前" title="窗口保持在最前">${icon('pin')}</button>` : ''}${p && offered('changes') ? `<button class="icon-btn" data-do="changes" aria-label="看没提交的改动" title="看没提交的改动（⇧⌘G）">${icon('diff')}</button>` : ''}<button class="icon-btn" id="panelToggle" data-do="panel" aria-pressed="${Boolean(app.panel?.open)}" aria-label="右侧面板" title="右侧面板">${icon('panel')}</button></div>`;
}

const pinShown = () => Boolean(store.capabilities.windowPin && (solo() || store.window.pinned));

let barShown = '';
function renderBar() {
  const html = barHtml();
  if (html === barShown && $('#bar').innerHTML) return;
  barShown = html;
  const key = document.activeElement?.closest('#bar') && document.activeElement;
  $('#bar').innerHTML = html;
  if (key) $(`#bar [data-do="${key.dataset.do}"]${key.dataset.id ? `[data-id="${key.dataset.id}"]` : ''}`)?.focus();
}

function mount(create) {
  app.body?.destroy();
  $('#main').innerHTML = '<header class="bar" id="bar"></header><div class="body" id="body"></div>';
  barShown = '';
  app.body = null;
  renderBar();
  app.body = create($('#body'));
  cover();
}

function showSession(id, view = 'chat') {
  if (app.sessionId === id && app.view === view && app.body) return;
  if (!session() || app.sessionId !== id) app.sessionId = id;
  app.view = view;
  const s = session();
  visit({ session: id, view });
  if (s.unread) store.mark(id, { unread: false }).catch(() => {});
  app.panel.enter(s.projectId);
  setCurrent(id);
  reveal(s.projectId);
  if (solo()) document.title = s.title; else store.setPref({ lastSession: id });
  mount((host) => (view === 'term' ? new TerminalView(host, s) : new ChatView(host, {
    session: { ...s, source: store.source(s.source).name, model: s.model || store.source(s.source).model },
    onSession: (next) => store.update(next),
    onOpen: openMade,
    onTerminal: () => DO.view('term'),
    ...(offered('new') ? { onNew: () => navigate(() => showStart(s.projectId)) } : {}),
    copy,
    onScrolled: (on) => $('#bar').classList.toggle('line', on),
  })));
}

/** 刚分出来或换出来的会话：接着看它。 */
function openMade(made, { starting } = {}) {
  if (starting && made.provisional) Transcript.launching(made.id, '');
  store.update(made);
  navigate(() => showSession(made.id));
}

function showStart(project = projectId()) {
  if (!store.project(project)) project = store.projects[0]?.id;
  if (!project) { noProjects(); return; }
  visit({ project });
  app.sessionId = null;
  app.view = 'chat';
  app.panel.enter(project);
  setCurrent(null);
  reveal(project);
  const origin = navigation;
  mount((host) => new StartView(host, { projectId: project, onCreated: (s) => {
    if (navigation !== origin) return false;
    navigate(() => showSession(s.id));
    return true;
  } }));
  app.body.composer.focus();
}

/** 单独窗口里的会话已经不在了。 */
function gone() {
  mount((host) => { host.innerHTML = '<div class="scroll"><div class="col"><div class="err" role="status"><h2>这个会话已经不在了</h2><p>可能被清理了。可以关掉这个窗口。</p></div></div></div>'; return { destroy() {} }; });
}

function noProjects() {
  app.sessionId = null;
  mount((host) => { host.innerHTML = '<div class="start"><div class="col"><h2>还没有项目</h2><p>' + (can('projectAdd') ? '添加一个文件夹，就能在里面开始会话。' : '在终端里打开一个项目文件夹并启动 agent，它就会出现在左侧。') + `</p><div class="do">${can('projectAdd') ? `<button class="btn primary" data-do="add-folder">${icon('folder-add')}添加文件夹</button>` : ''}${can('projectCreate') ? '<button class="btn" data-do="add-new">新建项目</button>' : ''}${can('projectClone') ? '<button class="btn" data-do="add-clone">从 Git 克隆</button>' : ''}</div></div></div>`; return { destroy() {} }; });
}

store.onChange(() => {
  const s = session();
  if (!s || !app.body) return;
  renderBar();
  app.body.setSession?.({ ...s, source: store.source(s.source).name, model: s.model || store.source(s.source).model });
});

/* ---------- 侧栏与遮挡 ---------- */
function setSide(open) {
  const was = sideOpen();
  $('#win').classList.toggle('no-side', !open);
  const b = $('#sideToggle');
  const name = open ? '收起侧栏' : '展开侧栏';
  b.setAttribute('aria-expanded', open);
  b.setAttribute('aria-label', name);
  b.title = name;
  app.panel?.layout();
  if (was !== open) slide([$('#side'), $('#main'), $('#panel')], (open ? 1 : -1) * $('#side').offsetWidth);
}
const sideOpen = () => !$('#win').classList.contains('no-side');

const hits = (a, b) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
function cover() {
  const modal = $('#zoom').open || dialogOpen();
  const menus = modal ? [] : menuRects();
  const over = (at) => modal || menus.some((r) => hits(r, at));
  app.panel?.setCovered(over);
  const term = $('#term');
  if (term && app.body?.setCovered) app.body.setCovered(Boolean(modal || app.panel?.covering || (menus.length && over(term.getBoundingClientRect()))));
}
onMenuChange(cover);
onDialogChange(cover);

/* ---------- 动作 ---------- */
/** 某项偏好改了以后，页面上哪里要跟着变。 */
function prefChanged(key) {
  if (key === 'theme') { applyTheme(); renderSidebar(); }
  if (key === 'textSize') applySize();
  if (key === 'toolDetail') app.body?.redraw?.();
  if (key === 'sendKey' || key === 'busyDelivery') app.body?.composer?.refresh();
  if (key === 'newDefaults') forgetControls();
  if (key === 'sidebarWidth') { layoutSide(); app.panel.layout(); }
}
const settings = (page) => openSettings({ page, projectId: projectId(), hooks: { changed: prefChanged, open: openSession } });

/** 把一段文字接在输入框里已有的内容后面，由用户自己发。 */
function compose(text) {
  const { panel } = app;
  if (panel.covering) panel.hide();
  if (app.view === 'term') navigate(() => showSession(app.sessionId, 'chat'));
  const key = app.body.composer?.key || app.sessionId || newKey(projectId());
  writeDraft(key, [draftOf(key).text.trimEnd(), text].filter(Boolean).join('\n\n'));
  app.body.composer?.reload();
  app.body.composer?.focus();
  toast('已放进输入框，看过以后再发送');
}

/** 打开一个会话。单独窗口只看自己的那个，别的另开窗口；左栏里没有的（比如子任务）先向宿主问一次。 */
async function openSession(id) {
  if (solo() && id !== app.sessionId) { openWindow(id); return; }
  if (!store.session(id)) {
    const origin = navigation;
    try {
      const { session: found } = await call('session.open', { sessionId: id, limit: 1 });
      if (origin !== navigation) { if (app.sessionId !== id) send('session.close', { sessionId: id }); return; }
      store.merge(found);
    } catch (err) { toast(explain(err, 'window')); return; }
  }
  navigate(() => showSession(id));
}

async function openWindow(id) {
  try { await call('session.window', { sessionId: id }); } catch (err) { toast(explain(err, 'window')); }
}
async function pinWindow() {
  try { store.window.pinned = (await call('window.pin', { on: !store.window.pinned })).pinned; renderBar(); } catch { toast('没能改变窗口的位置'); }
}

function openPane(kind, id = projectId(), opener = document.activeElement) {
  if (!store.project(id)) return;
  if (projectId() !== id) navigate(() => showStart(id));
  if (!app.panel.open) app.panel.opener = opener;
  app.panel.openPane(kind, id);
}

async function copy(text, done = '已复制') {
  try { await call('clipboard.write', { text }); if (done) toast(done); return true; } catch { toast('没有复制成功'); return false; }
}

function openPath(el, e) {
  const { path, kind, project, line, end } = el.dataset;
  const { panel } = app;
  if (!el.closest('#panel')) panel.opener = el;
  if (kind === 'dir') panel.openFolder(path, project); else panel.openFile(path, project, { line: Number(line) || 0, end: Number(end) || 0 });
  // 用键盘打开时把焦点带过去；用鼠标时留在原处，方便继续聊天。
  if (e.detail === 0) $('#pTabs [aria-selected="true"]')?.focus();
}

function openProjectFolder(id, options) {
  const p = store.project(id);
  if (p) app.panel.openFolder(p.path, p.id, { ...options, top: p.browseRoot });
}

function leftProjects(ids) { if (ids.includes(projectId()) || !store.projects.length) navigate(() => showStart(store.projects.find((p) => !ids.includes(p.id))?.id)); }

/** 会话结束或重新打开了：正在看它就留在它的聊天记录里，写着的字和焦点都不动。 */
async function sessionChanged(id) {
  if (app.sessionId !== id) return;
  if (app.view === 'term') { showSession(id); return; }
  await Transcript.reread(id);
}

/** 换模型、强度、模式；会放开权限的先问。 */
async function setControl(kind, id) {
  const { body } = app;
  const picker = body.composer.live.controls?.[kind];
  // 空的是新会话页里的“默认”：不指定，由 agent 自己决定。
  const option = id === '' ? picker : picker?.options.find((o) => o.id === id);
  if (!option || (picker.current || '') === id) return;
  if (option.risky && !await ask({ title: `切到“${option.label}”？`, text: '之后它会直接运行命令、修改文件，不再逐项问你。只影响这个会话。', action: '切换', danger: true })) return;
  if (body === app.body) body.setControl(kind, id, Boolean(option.risky));
}

const DO = {
  ...sidebarActions,
  ...sideActions({
    start: (id) => navigate(() => showStart(id)),
    session: (id, view) => navigate(() => showSession(id, view)),
    folder: openProjectFolder,
    changes: (id) => openPane('changes', id),
    window: openWindow,
    end: (id) => endSession(id, sessionChanged),
    archive: (ids, at) => archive(ids, sessionChanged, at),
    unarchive,
    hidden: () => settings('hidden'),
    copy,
    // 正在看的项目被关掉了，换到别处。
    left: leftProjects,
  }),
  menu: (_, el) => openSideMenu(el.closest('[data-menu]')),
  command: (id) => { closeMenu(true); COMMAND[id](); },
  open: (id) => { openSession(id); if (innerWidth <= 760) setSide(false); },
  'new-in': (id) => navigate(() => showStart(id)),
  view: (id) => { navigate(() => showSession(app.sessionId, id)); $(`#bar [data-do="view"][data-id="${id}"]`)?.focus(); },
  'conflict-terminal': () => {
    const target = app.body.conflictTarget?.();
    if (target) navigate(() => showSession(target, 'term'));
    else app.body.deliveryChanged?.();
  },
  retry: () => app.body.retry(),
  'cancel-pending': () => app.body.historySend?.cancel(),
  older: () => app.body.older(),
  end: () => app.body.toEnd(),
  diff: (_, el) => app.body.toggleDiff(el),
  send: () => app.body.composer.submit(),
  restore: (id) => app.body.restore(id),
  forget: (id) => app.body.forget(id),
  resend: (_, el) => app.body.resend(el),
  stop: () => app.body.stop?.(),
  deliver: (id) => app.body.composer.submit({ delivery: id }),
  'clear-send': async () => {
    const { body } = app;
    if (await ask({ title: '清空终端里的草稿？', text: '终端输入框里那段没发的内容会被清掉，找不回来。清空后马上发送这条消息。', action: '清空并发送', danger: true }) && body === app.body) body.composer.submit({ clearDraft: true });
  },
  'send-how': (_, el) => app.body.composer.openHow(el),
  'set-how': (id) => { closeMenu(); app.body.composer.setHow(id); },
  ...Object.fromEntries(['up', 'down', 'edit', 'undo', 'save', 'cancel', 'resume', 'back', 'forget'].map((k) => [`queue-${k}`, (id) => app.body.queueAct(k, id)])),
  msg: (id, el) => app.body.act(id, el),
  'edit-cancel': () => app.body.endEdit(),
  tasks: () => app.body.toggleTasks(),
  pin: () => pinWindow(),
  changes: (_, el) => openPane('changes', undefined, el),
  answer: (id) => app.body.answer(id),
  'answer-pick': (id) => app.body.answerPick(id),
  'answer-send': () => app.body.answerSend(),
  'answer-cancel': () => app.body.answerCancel(),
  'ask-more': () => app.body.answerMore(),

  plus: (_, el) => app.body.composer.openPlus(el),
  attach: () => { closeMenu(); app.body?.composer?.pick(); },
  insert: (sign) => { closeMenu(); app.body.composer.insert(sign); },
  ctl: (kind, el) => el.ariaDisabled !== 'true' && app.body.composer.openControls(el, kind),
  'ctl-all': (_, el) => el.ariaDisabled !== 'true' && app.body.composer.openControls(el),
  'ctl-retry': () => { closeMenu(true); app.body.retryControls(); },
  usage: (_, el) => openUsage(el, app.body.composer.live.controls),
  compact: () => { closeMenu(true); app.body.compact?.(); },
  'ctl-set': (id, el) => { const kind = el.dataset.to; closeMenu(true); setControl(kind, id); },
  'ctl-again': () => { const unset = app.body.takeUnset(); if (unset) setControl(unset.kind, unset.id); },
  unfile: (i) => app.body.composer.remove(Number(i)),
  'note-close': () => { if (app.body.data) app.body.data.failure = null; app.body.note(''); $('#input')?.focus(); },

  'pick-project': (_, el) => openMenu(el, store.tags.map((t) => {
    const list = store.projects.filter((p) => p.tagId === t.id);
    return list.length ? cap(t.name) + list.map((p) => item({ run: 'set-project', id: p.id, lead: icon('folder'), label: p.name, checked: p.id === app.body.projectId })).join('') : '';
  }).join(''), { label: '项目' }),
  'set-project': (id) => { closeMenu(); app.panel.enter(id); app.body.setProject(id); reveal(id); },
  'recent-away': () => app.body.flipRecent(),
  'recent-more': () => app.body.moreArchived(),
  'pick-source': (id) => app.body.setSource(id),

  url: (_, el, e) => { e.preventDefault(); call('app.openUrl', { url: el.getAttribute('href') }).catch(() => toast('没能打开浏览器')); },
  file: (_, el, e) => { e.preventDefault(); openPath(el, e); },
  zoom: (_, el) => zoom(el),
  original: (_, el) => app.body.showOriginal(el),
  output: (id, el) => app.body.showOutput(id, el),
  'zoom-close': () => $('#zoom').close(),
  'diagram-source': (_, el) => { toggleSource(el); const row = el.closest('.msg'); if (row) app.body.list?.touched(row.dataset.id); },
  'copy-code': async (_, el) => {
    if (!await copy(el.closest('.code').querySelector('code').textContent, '')) return;
    el.innerHTML = icon('check');
    setTimeout(() => { el.innerHTML = icon('copy'); }, 1200);
  },

  panel: (_, el) => { const { panel } = app; if (panel.open) panel.hide(); else { panel.opener = el; if (panel.current) panel.show(); else openProjectFolder(projectId()); } },
  'p-add': (_, el) => openMenu(el, [item({ run: 'p-open', id: 'dir', lead: icon('folder-open'), label: '项目文件夹' }), offered('changes') && item({ run: 'p-open', id: 'changes', lead: icon('diff'), label: '没提交的改动', keys: '⇧⌘G' }), offered('web-preview') && item({ run: 'p-open', id: 'web', lead: icon('web'), label: '本机网页', keys: '⇧⌘L' })].filter(Boolean).join(''), { align: 'end', label: '打开别的内容' }),
  'p-open': (id) => { closeMenu(); if (id === 'dir') openProjectFolder(projectId()); else openPane(id, undefined, app.panel.opener); },
  pane: (id, el) => app.panel.current.pane.act(el.dataset.act, id),
  'p-close': () => app.panel.hide(),
  'p-max': () => app.panel.toggleMax(),
  'p-tab': (id) => { app.panel.select(app.panel.tabs.find((t) => t.id === id)); $('#pTabs [aria-selected="true"]').focus(); },
  'p-shut': (id) => app.panel.closeTab(id),
  'p-view': (id) => app.panel.setView(id),
  'p-copy': () => app.panel.run('clipboard.write', '已复制路径'),
  'p-reveal': () => app.panel.run('files.reveal'),
  'p-external': () => app.panel.run('files.openExternal'),
  'p-reload': () => app.panel.reload(),
  'd-dir': (_, el) => app.panel.current.pane.toggle(el.dataset.path),
  'd-go': (_, el) => app.panel.current.pane.go(el.dataset.path),
  'd-retry': (_, el) => app.panel.current.pane.load(el.dataset.path),
};

document.addEventListener('click', (e) => {
  const el = e.target.closest('[data-do]');
  if (menuOpen() && !inMenu(e.target) && !menuOpener()?.contains(e.target)) closeMenu();
  if (el) DO[el.dataset.do]?.(el.dataset.id, el, e);
  else if (e.target.closest('a[href]')) e.preventDefault(); // 没有接上动作的链接一律不跳转
});
// 中键和拖放也不能让页面离开。
document.addEventListener('auxclick', (e) => { if (e.target.closest('a')) e.preventDefault(); });
for (const type of ['dragover', 'drop']) document.addEventListener(type, (e) => { if (!e.defaultPrevented) e.preventDefault(); });
document.addEventListener('toggle', (e) => { if (e.target.dataset?.open) app.body?.onToggle?.(e.target); }, true);

document.addEventListener('keydown', (e) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (menuKeys(e)) return;
  if (e.target.closest?.('#pTabs')) app.panel.onTabKey(e);
  if (dialogOpen()) return;
  if (e.key === 'Escape') {
    if ($('#zoom').open) return;
    if (document.activeElement === $('#q')) { clearSearch(); return; }
    if (clearPicked()) return;
    if (app.panel?.open && (app.panel.covering || $('#panel').contains(document.activeElement))) app.panel.hide();
    return;
  }
  // 没有右键的时候，用键盘也能打开这一行的菜单。
  if (e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) { const box = e.target.closest?.('[data-menu]'); if (box) { e.preventDefault(); openSideMenu(box); } return; }
  const command = commandOf(e);
  if (!command || !offered(command)) return;
  e.preventDefault();
  COMMAND[command]();
});

const alive = (e) => (e.session ? Boolean(store.session(e.session)) : Boolean(store.project(e.project)));
function travel(by) {
  const to = step(by, alive);
  if (to) navigate(() => (to.session ? showSession(to.session, store.session(to.session).live ? to.view : 'chat') : showStart(to.project)));
}
function nearby(by) {
  const ids = visibleSessions();
  if (!ids.length) return;
  const i = ids.indexOf(app.sessionId);
  const id = ids[i < 0 ? (by > 0 ? 0 : ids.length - 1) : (i + by + ids.length) % ids.length];
  navigate(() => showSession(id));
  $(`#tree [data-key="s-${CSS.escape(id)}"]`)?.scrollIntoView({ block: 'nearest' });
}
/** 这个窗口里有没有这条命令：宿主没有的能力、单独窗口用不上的都不算。 */
const NOT_SOLO = new Set(['new', 'search', 'toggle-sidebar', 'previous-session', 'next-session', 'back', 'forward', 'session-window']);
function offered(id) {
  if (solo() && NOT_SOLO.has(id)) return false;
  const need = { changes: 'changes', 'web-preview': 'webPreview', 'session-window': 'sessionWindow', 'pin-window': 'windowPin' }[id];
  return !need || Boolean(store.capabilities[need]);
}
/** 命令面板只列现在用得上的。 */
function usable(id) {
  const s = session();
  const chat = s && app.view === 'chat' && app.body?.list;
  if (!offered(id)) return false;
  switch (id) {
    case 'rename-session': return Boolean(s && !s.provisional && store.capabilities.sessionRename);
    case 'end-session': return Boolean(s?.live && !s.provisional && !s.ending && can('sessionEnd'));
    case 'find': return Boolean(chat);
    case 'stop': return Boolean(app.body?.composer?.live.stop && app.body.composer.busy);
    case 'attach': return Boolean(app.body?.composer?.context().attach);
    case 'terminal': return Boolean(s?.live && app.view === 'chat');
    case 'chat': return Boolean(s && app.view === 'term');
    case 'back': return Boolean(step(-1, alive, false));
    case 'forward': return Boolean(step(1, alive, false));
    case 'session-window': return Boolean(s && !s.provisional);
    case 'detail': return Boolean(chat);
    case 'changes': return Boolean(store.project(projectId()) && store.project(projectId()).git !== false);
    case 'web-preview': return Boolean(projectId());
    case 'new': return Boolean(store.projects.length);
    case 'add-folder': return can('projectAdd');
    case 'new-project': return can('projectCreate');
    case 'clone-project': return can('projectClone');
    case 'new-tag': return can('tagManage');
    default: return true;
  }
}

const COMMAND = {
  palette: () => openPalette(usable),
  shortcuts: () => { closeMenu(); showShortcuts(offered, sendKeys()); },
  find: () => app.body?.find?.(),
  back: () => travel(-1),
  forward: () => travel(1),
  'previous-session': () => nearby(-1),
  'next-session': () => nearby(1),
  'rename-session': () => { if (!usable('rename-session')) return; reveal(session().projectId); rename('sess', app.sessionId, 'tree'); },
  'end-session': () => { if (usable('end-session')) endSession(app.sessionId, sessionChanged); },
  terminal: () => DO.view('term'),
  chat: () => DO.view('chat'),
  new: (id) => navigate(() => showStart(id && store.project(id) ? id : undefined)),
  search: () => { setSide(true); $('#q').focus(); },
  settings: () => { closeMenu(); settings(); },
  changes: () => openPane('changes'),
  'web-preview': () => openPane('web'),
  'session-window': () => { if (usable('session-window')) openWindow(app.sessionId); },
  'pin-window': pinWindow,
  detail: () => {
    const list = [['brief', '简略'], ['normal', '标准'], ['full', '详细']];
    const next = list[(list.findIndex(([id]) => id === (store.prefs.toolDetail || 'normal')) + 1) % list.length];
    store.setPref({ toolDetail: next[0] });
    prefChanged('toolDetail');
    toast(`工具过程：${next[1]}`);
  },
  'add-folder': () => DO['add-folder'](),
  'new-project': () => DO['add-new'](),
  'clone-project': () => DO['add-clone'](),
  'new-tag': () => DO['add-tag'](),
  stop: () => { if (usable('stop')) DO.stop(); },
  attach: () => DO.attach(),
  'toggle-sidebar': () => setSide(!sideOpen()),
  'toggle-panel': () => DO.panel(null, $('#panelToggle')),
  'open-file': () => openProjectFolder(projectId(), { search: true }),
  'open-session': (id, given) => {
    if (!given && app.panel && !store.session(id)) return;
    navigate(() => {
      if (given) store.merge(given);
      if (store.session(id)) showSession(id); else showStart();
    });
  },
};
on('app.command', ({ command, id, session: given }) => { if (offered(command)) COMMAND[command]?.(given?.id || id, given); });
onDraftSynced((key) => { if (app.body?.composer?.key === key) app.body.composer.reload(); });
on('prefs.changed', ({ patch }) => { for (const key of Object.keys(patch)) prefChanged(key); });
on('session.renamed', ({ from, session: next }) => {
  if (from === next.id) return;
  const was = app.sessionId === from;
  if (was) app.sessionId = next.id;
  renameInSidebar(from, next.id);
  renameDraft(from, next.id);
  renameVisit(from, next.id);
  store.rename(from, next);
  if (was && !solo()) store.setPref({ lastSession: next.id });
  renameTranscript(from, next.id);
});
on('window.state', ({ fullscreen, pinned }) => {
  $('#win').classList.toggle('fullscreen', fullscreen);
  if (pinned !== undefined && app.body) { store.window.pinned = pinned; renderBar(); }
});
// 离开期间有了新内容，回到窗口就算看过了。
addEventListener('focus', () => { const s = session(); if (s?.unread) store.mark(s.id, { unread: false }).catch(() => {}); });

// 顶部空白处可以拖动窗口。
const onHandle = (e) => !e.target.closest('button, input, a, [role="tab"], .p-body, .p-info') && e.target.closest('.bar, .p-tabs, .side') && e.clientY < 52;
document.addEventListener('mousedown', (e) => { if (e.button === 0 && e.detail === 1 && onHandle(e)) send('window.drag'); });
document.addEventListener('dblclick', (e) => { if (onHandle(e)) send('window.zoom'); });

$('#newBtn').addEventListener('click', () => COMMAND.new());
$('#setBtn').addEventListener('click', () => COMMAND.settings());
$('#sideToggle').addEventListener('click', () => setSide(!sideOpen()));
initZoom(cover);
addEventListener('resize', () => closeMenu());
$('#side').addEventListener('contextmenu', (e) => {
  if (e.target.matches('input')) return;
  e.preventDefault();
  const box = e.target.closest('[data-menu]');
  if (box) openSideMenu(box, { x: e.clientX, y: e.clientY });
  else if (e.target.closest('#tree, #sideHead')) openAddMenu($('#addBtn'), '', { x: e.clientX, y: e.clientY });
  else closeMenu();
});
// 新会话页里“最近的会话”和左栏的会话是同一份菜单。
document.addEventListener('contextmenu', (e) => {
  const box = e.target.closest('#recent [data-menu]');
  if (!box) return;
  e.preventDefault();
  openSideMenu(box, { x: e.clientX, y: e.clientY });
});
initDrag($('#tree'), {
  can: () => ({ order: can('projectOrder') && !$('#q').value && look().sort === 'manual', tag: can('moveProject'), tags: can('tagManage') && !$('#q').value }),
  plain: plainTag,
  many: (id) => (isPicked('proj', id) && can('projectBatch') ? pickedIds() : [id]),
  name: (kind, id) => (kind === 'tag' ? store.tags.find((t) => t.id === id) : store.project(id))?.name || '',
  hold: holdSidebar,
  drop: dropped,
});
initMenu();

/* 从访达把文件夹拖进左栏：落在哪个分组就加到哪个分组。 */
{
  const side = $('#side');
  let over = null;
  const files = (e) => can('folderDrop') && can('projectAdd') && e.dataTransfer?.types.includes('Files');
  const mark = (row) => { if (row === over) return; over?.classList.remove('drop'); over = row; over?.classList.add('drop'); };
  const groupAt = (e) => e.target.closest('#tree .grp')?.querySelector('.tag-row') || null;
  side.addEventListener('dragover', (e) => { if (!files(e)) return; e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; side.classList.add('drop-in'); mark(groupAt(e)); });
  const leave = () => { side.classList.remove('drop-in'); mark(null); };
  side.addEventListener('dragleave', (e) => { if (!side.contains(e.relatedTarget)) leave(); });
  side.addEventListener('drop', (e) => { if (!files(e)) return; e.preventDefault(); const tagId = over?.dataset.tag || ''; leave(); dropFolders(tagId); });
}

/* ---------- 启动 ---------- */
async function start() {
  try {
    $('#main').innerHTML = '<div class="body"><div class="col"><p class="now" role="status">正在连接牧云后台…</p></div></div>';
    await connect();
    await store.init();
  } catch (err) {
    const reason = {
      backend_incompatible: '已有后台是官方 Herdr 或版本不兼容，牧云没有替换它。请先保存会话，确认可以结束后自行退出原后台，再重试。',
      backend_busy: '已有后台尚未就绪或没有响应。请稍后重试，牧云不会停止它或再开一个。',
      backend_blocked: '后台地址被占用或无法访问。请检查 Herdr 配置目录的权限和地址后重试。',
      backend_timeout: '等待后台启动超时。请稍后重试，若仍失败，请将牧云拖入“应用程序”再打开。',
      backend_absent: '指定的后台没有运行。请先启动这个会话，或直接打开牧云使用默认后台。',
      backend_missing: '没有找到自带的后台程序。请将完整的牧云应用拖入“应用程序”后重试。',
      backend_failed: '自带后台启动失败。请将牧云拖入“应用程序”后重试。',
    }[err.code] || '请检查后台服务后重试。会话和正在运行的 agent 不受影响。';
    $('#main').innerHTML = `<header class="bar" id="bar"></header><div class="body"><div class="col"><div class="err" role="alert"><h2>没能连接后台服务</h2><p>${esc(reason)}</p><div class="do"><button class="btn primary" id="again">重试</button></div></div></div></div>`;
    $('#again').addEventListener('click', () => location.reload(), { once: true });
    return;
  }
  if (!store.capabilities.create) $('#newBtn').title = '暂不支持新建会话，请到终端操作';
  applyTheme();
  applySize();
  $('#win').classList.toggle('fullscreen', store.fullscreen);
  initSideWidth(() => app.panel.layout());
  initSplit();
  app.panel = new Panel({ onLayout: () => { renderBarToggle(); cover(); }, onCompose: compose, addable: offered('changes') || offered('web-preview') });
  $('#win').classList.toggle('solo', solo());
  setSide(innerWidth > 760 && !solo());
  initSidebar();
  initProjects({
    start: (id) => navigate(() => showStart(id)),
    left: leftProjects,
    here: () => { const at = navigation; return () => at === navigation; }, // 用户有没有去别处
  });
  if (pendingNavigation) {
    const action = pendingNavigation;
    pendingNavigation = null;
    action();
    return;
  }
  const origin = navigation;
  const last = await lastSession(origin);
  if (origin !== navigation) return;
  if (solo() && !store.session(last)) { gone(); return; }
  if (last && store.session(last)) showSession(last); else showStart(store.projects[0]?.id);
}
/** 上次看的会话。侧栏还没读到它时，向宿主问一次。 */
async function lastSession(origin) {
  const id = solo() ? store.window.sessionId : store.prefs.lastSession;
  if (id && !store.session(id)) {
    try {
      const page = await call('session.open', { sessionId: id, limit: 1 });
      if (origin !== navigation) {
        // Never close a newer subscription for the same session.
        if (app.sessionId !== id) send('session.close', { sessionId: id });
        return null;
      }
      if (page.session.id === id) store.merge(page.session);
    } catch { /* 已经不在了，换别的 */ }
  }
  return store.session(id) ? id : solo() ? null : store.live[0];
}
const renderBarToggle = () => $('#panelToggle')?.setAttribute('aria-pressed', String(app.panel.open));
start();
