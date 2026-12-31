// 右侧面板：标签、宽度、文件的读取状态和自动更新。
// 文件预览在 viewers.js；文件夹、看改动、网页预览各是一个“格子”：{el, reload(), setShown?, setCovered?, destroy?}。
import { $, element, esc, icon, statusIcon, toast } from '../lib/dom.js';
import { bindGrip } from '../lib/grip.js';
import { baseName, size } from '../lib/format.js';
import { iconFor, viewsOf } from '../lib/file-types.js';
import { call, on, send } from '../bridge/index.js';
import { explain } from '../errors.js';
import { store } from '../store.js';
import { ChangesView } from './changes/index.js';
import { FolderView } from './folder.js';
import { createViewer, stateHtml } from './viewers.js';
import { WebPane } from './web.js';

const VIEW_NAME = { markdown: '预览', html: '预览', table: '表格', code: '源码' };
const PANE = { changes: { name: '改动', icon: 'diff' }, web: { name: '网页预览', icon: 'web' } };
const KEEP = 4; // 最近几个项目的预览留在页面里，更早的只记住标签和位置
const MIN = 340, MAIN_MIN = 420;

export class Panel {
  /** onCompose(text) 把文字放进输入框；addable 说明有没有文件夹以外的内容可以打开。 */
  constructor({ onLayout, onCompose, addable }) {
    Object.assign(this, { onLayout, onCompose, addable, spaces: new Map(), max: false });
    this.space = this.spaceOf('');
    this.width = Number(store.prefs.panelWidth) || 560;
    this.win = $('#win');
    this.host = $('#panel');
    this.host.innerHTML = `<div class="grip" id="grip" role="separator" aria-orientation="vertical" aria-label="调整右侧面板宽度" tabindex="0"></div>
      <div class="p-tabs"><div class="p-list" id="pTabs" role="tablist" aria-label="打开的内容"></div><button class="icon-btn" data-do="p-add" id="pAdd" aria-haspopup="menu" aria-label="打开别的内容" title="打开别的内容"${this.addable ? '' : ' hidden'}>${icon('plus')}</button><button class="icon-btn" data-do="p-max" id="pMax"></button><button class="icon-btn" data-do="p-close" aria-label="关闭右侧面板" title="关闭右侧面板">${icon('x')}</button></div>
      <div class="p-info" id="pInfo"></div><div id="pNote"></div><div class="p-body" id="pBody"></div>`;
    this.bindGrip();
    on('file.changed', (e) => this.onFileChanged(e));
    addEventListener('resize', () => this.layout());
  }

  /* ---------- 每个项目各有一组标签 ---------- */
  spaceOf(projectId) {
    const space = this.spaces.get(projectId) || { tabs: [], current: null, open: false };
    this.spaces.delete(projectId);
    this.spaces.set(projectId, space);
    return space;
  }

  get tabs() { return this.space.tabs; }
  get current() { return this.space.current; }
  set current(tab) { this.space.current = tab; }
  get open() { return this.space.open; }
  set open(on) { this.space.open = on; }

  /** 换到另一个项目：收起这边的标签，恢复那边上次看到的样子。 */
  enter(projectId) {
    const next = this.spaceOf(projectId);
    if (next === this.space) return;
    this.saveScroll();
    for (const t of this.tabs) t.page.hidden = true;
    this.space = next;
    this.max = false;
    this.opener = null;
    // 离开期间没有监听，回来时都要补查一次。
    for (const t of this.tabs) if (t.kind === 'file' && t.status === 'ready') t.stale = true;
    [...this.spaces.values()].slice(0, -KEEP).forEach((space) => space.tabs.forEach(release));
    this.layout();
    this.watchFiles();
    if (this.current) this.select(this.current);
  }

  /* ---------- 大小与位置 ---------- */
  layout() {
    const { win } = this;
    const total = win.clientWidth;
    const side = win.classList.contains('no-side') || total <= 760 ? 0 : $('#side').offsetWidth;
    const width = Math.max(MIN, Math.min(this.width, total - side - 80));
    this.over = this.open && !this.max && total - side - width < MAIN_MIN;
    this.host.hidden = !this.open;
    this.host.style.setProperty('--panel-now', `${width}px`);
    win.classList.toggle('panel-over', this.over);
    win.classList.toggle('panel-max', this.open && this.max);
    $('#main').inert = this.open && this.max; // 被完全盖住时不接收焦点
    const grip = $('#grip');
    grip.setAttribute('aria-valuenow', Math.round(width));
    grip.setAttribute('aria-valuemin', MIN);
    grip.setAttribute('aria-valuemax', Math.max(MIN, total - side - 80));
    if (this.maxShown !== this.max) {
      this.maxShown = this.max;
      const button = $('#pMax');
      button.innerHTML = icon(this.max ? 'shrink' : 'expand');
      button.title = this.max ? '还原' : '放大';
      button.setAttribute('aria-label', this.max ? '还原右侧面板' : '放大右侧面板');
    }
    this.syncPanes();
    this.onLayout();
  }

  /** 告诉每个格子现在看不看得见；看不见时它们不占宿主的资源。 */
  syncPanes() {
    const now = this.open ? this.current : null;
    const all = [...this.spaces.values()].flatMap((s) => s.tabs).filter((t) => t.pane?.setShown);
    for (const t of all) if (t !== now) t.pane.setShown(false);
    now?.pane?.setShown?.(true);
  }

  /** 网页是原生视图，菜单和弹窗盖上来时要先让开。test(rect) 说明有没有盖住。 */
  setCovered(test) { this.current?.pane?.setCovered?.(test); }

  get covering() { return this.open && (this.over || this.max); }

  bindGrip() {
    const set = (width) => { this.width = Math.max(MIN, Math.min(Math.round(width), this.win.clientWidth - 80)); this.layout(); };
    bindGrip($('#grip'), {
      win: this.win, toward: -1,
      size: () => this.host.offsetWidth,
      set, reset: () => set(560),
      done: () => store.setPref({ panelWidth: this.width }),
    });
  }

  show() { if (!this.open) { this.open = true; this.layout(); } }

  hide() {
    if (!this.open) return;
    this.saveScroll();
    this.open = false;
    this.max = false;
    this.layout();
    if (this.opener?.isConnected) this.opener.focus({ preventScroll: true }); else $('#input')?.focus();
  }

  toggleMax() { this.saveScroll(); this.max = !this.max; this.layout(); $('#pMax').focus(); }

  /* ---------- 标签 ---------- */
  openFolder(path, projectId, { search = false, top } = {}) {
    this.openTab({ kind: 'dir', path, projectId, top });
    if (search) this.current.pane.focusSearch();
  }

  /** 看改动、网页预览：每个项目各一个。 */
  openPane(kind, projectId) { this.openTab({ kind, path: `${kind}:${projectId}`, projectId }); }

  makePane(tab) {
    if (tab.kind === 'dir') return new FolderView(tab);
    if (tab.kind === 'changes') return new ChangesView(tab, { compose: this.onCompose, openFile: (path, projectId) => this.openFile(path, projectId) });
    return new WebPane(tab, { onTitle: (title) => { if (tab.title !== title) { tab.title = title; this.renderTabs(); } } });
  }

  openFile(path, projectId, { line = 0, end = 0 } = {}) {
    this.openTab({ kind: 'file', path, projectId, line, end });
  }

  openTab(want) {
    let tab = this.tabs.find((t) => t.kind === want.kind && t.path === want.path && (t.kind !== 'dir' || t.projectId === want.projectId)); // 文件夹能看的范围跟着项目走
    if (!tab) {
      tab = { ...want, id: `${want.kind}-${crypto.randomUUID()}`, status: 'new', page: element('<div class="p-page"></div>') };
      $('#pBody').append(tab.page);
      const at = this.tabs.indexOf(this.current);
      this.tabs.splice(at + 1 || this.tabs.length, 0, tab);
      this.watchFiles();
    }
    this.show();
    const again = tab === this.current;
    Object.assign(tab, { line: want.line || 0, end: want.end || 0 });
    if (tab.line && tab.views?.includes('code')) tab.view = 'code';
    this.select(tab);
    // 再点一次同一个链接：重新定位，出错的重新读。
    if (tab.status === 'ready' && tab.line) this.showView(tab);
    else if (again && tab.status === 'error') this.read(tab);
  }

  select(tab) {
    if (this.current !== tab) this.saveScroll();
    this.current = tab;
    for (const t of this.tabs) t.page.hidden = t !== tab;
    this.renderTabs();
    this.renderInfo();
    if (tab.kind !== 'file') {
      if (!tab.pane) { tab.pane = this.makePane(tab); tab.page.append(tab.pane.el); tab.status = 'ready'; }
      this.syncPanes();
    } else if (tab.status === 'new') this.read(tab);
    else if (tab.stale) this.refresh(tab);
    if (tab.kind === 'file') this.syncPanes();
    this.restoreScroll(tab);
    this.onLayout();
  }

  closeTab(id) {
    const at = this.tabs.findIndex((t) => t.id === id);
    if (at < 0) return;
    const [tab] = this.tabs.splice(at, 1);
    tab.pane?.destroy?.();
    tab.page.remove();
    tab.closed = true;
    this.watchFiles();
    if (tab !== this.current) { this.renderTabs(); return; }
    this.current = null;
    const next = this.tabs[Math.min(at, this.tabs.length - 1)];
    if (next) { this.select(next); $('#pTabs [aria-selected="true"]')?.focus(); } else this.hide();
  }

  saveScroll() {
    const view = this.current?.page.querySelector('.p-view');
    if (view) this.current.scroll = [view.scrollLeft, view.scrollTop];
  }

  restoreScroll(tab) {
    const view = tab.page.querySelector('.p-view');
    if (view && tab.scroll) view.scrollTo(...tab.scroll);
  }

  renderTabs() {
    $('#pTabs').innerHTML = this.tabs.map((t) => {
      const on = t === this.current;
      const name = esc(t.title || PANE[t.kind]?.name || baseName(t.path));
      return `<div class="p-tab${on ? ' on' : ''}" title="${PANE[t.kind] ? name : esc(t.path)}"><button class="go" role="tab" aria-selected="${on}" tabindex="${on ? 0 : -1}" data-do="p-tab" data-id="${t.id}">${icon(PANE[t.kind]?.icon || iconFor(t.path, t.kind))}<span class="cut">${name}</span></button><button class="icon-btn shut" data-do="p-shut" data-id="${t.id}" aria-label="关闭 ${name}">${icon('x')}</button></div>`;
    }).join('');
    $('#pTabs .on')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }

  renderInfo() {
    const t = this.current;
    $('#pInfo').hidden = Boolean(PANE[t.kind]);
    if (PANE[t.kind]) { $('#pNote').innerHTML = ''; return; }
    const project = store.project(t.projectId);
    const root = project && `${project.path.replace(/\/$/, '')}/`;
    const shown = root && t.path.startsWith(root) ? `${project.name}/${t.path.slice(root.length)}` : t.path;
    const button = (act, name, glyph) => `<button class="icon-btn" data-do="${act}" aria-label="${name}" title="${name}">${icon(glyph)}</button>`;
    $('#pInfo').innerHTML = `<span class="path cut" title="${esc(t.path)}"><bdi>${esc(shown)}</bdi></span>
      ${t.views?.length > 1 ? `<div class="seg" role="group" aria-label="查看方式">${t.views.map((v) => `<button data-do="p-view" data-id="${v}" aria-pressed="${v === t.view}">${VIEW_NAME[v]}</button>`).join('')}</div>` : ''}
      ${button('p-copy', '复制路径', 'copy')}${button('p-reveal', '在访达中显示', 'folder')}${t.kind === 'file' ? button('p-external', '用默认应用打开', 'out') : ''}${button('p-reload', '重新读取', 'reload')}`;
    $('#pNote').innerHTML = t.note ? `<div class="p-note" role="status">${esc(t.note)}${t.noteAction ? `<button class="link" data-do="p-reload">${t.noteAction}</button>` : ''}</div>` : '';
  }

  /* ---------- 读取 ---------- */
  async read(tab) {
    const ticket = tab.ticket = Symbol('read');
    tab.status = 'loading';
    tab.viewer = null;
    // 很快读完时不闪一下“正在读取”。
    const slow = setTimeout(() => {
      tab.page.innerHTML = `<div class="p-load" aria-busy="true"><div class="now" role="status">${statusIcon('running')}正在读取 ${esc(baseName(tab.path))}</div>${[92, 84, 58, 88, 72].map((w) => `<i class="sk" style="width:${w}%"></i>`).join('')}</div>`;
    }, 120);
    try {
      const data = await call('files.read', { path: tab.path });
      if (tab.ticket !== ticket || tab.closed) return;
      tab.data = data;
      tab.views = viewsOf(tab.path, data.format);
      if (!tab.views.includes(tab.view)) tab.view = tab.views[0];
      if (tab.line && tab.views.includes('code')) tab.view = 'code';
      await this.showView(tab, true);
      if (tab.ticket !== ticket) return;
      tab.status = 'ready';
      if (!tab.line) this.restoreScroll(tab);
      Object.assign(tab, { note: '', noteAction: '', stale: false });
    } catch (err) {
      if (tab.ticket !== ticket || tab.closed) return;
      tab.status = 'error';
      tab.views = null;
      const missing = err.code === 'not_found';
      const text = `${explain(err, 'file')}${err.code === 'too_large' && err.size ? `（${size(err.size)}）` : ''}`;
      const title = { not_found: '找不到这个文件', too_large: '文件太大', denied: '没有读取权限' }[err.code] || '没能读取这个文件';
      tab.page.innerHTML = `<div class="p-view" tabindex="0">${stateHtml(title, `${esc(text)}<br>${esc(tab.path)}`, { external: !missing, retry: err.code !== 'too_large' })}</div>`;
    } finally {
      clearTimeout(slow);
    }
    if (tab === this.current) this.renderInfo();
  }

  /** 显示当前选中的看法；已经建好的直接用，定位行号时不重建。 */
  async showView(tab, fresh = false) {
    if (fresh || !tab.viewer || tab.shownView !== tab.view) {
      const view = tab.view;
      const viewer = await createViewer(view, tab);
      if (tab.closed || tab.view !== view) return;
      tab.viewer = viewer;
      tab.shownView = view;
      tab.page.replaceChildren(viewer.el);
    }
    if (tab.line) tab.viewer.locate?.(tab.line, tab.end);
    if (tab === this.current) this.renderInfo();
  }

  setView(view) {
    const t = this.current;
    Object.assign(t, { view, line: 0, scroll: null });
    this.showView(t).then(() => $(`#pInfo [data-do="p-view"][data-id="${view}"]`)?.focus());
  }

  /* ---------- 自动更新 ---------- */
  watchFiles() { send('files.watch', { paths: this.tabs.filter((t) => t.kind === 'file').map((t) => t.path) }); }

  onFileChanged({ path, rev, state }) {
    const tab = this.tabs.find((t) => t.kind === 'file' && t.path === path);
    if (!tab) return;
    if (state === 'deleted') {
      if (tab.status === 'ready') Object.assign(tab, { note: '文件已被移动或删除，下面是最后一次读到的内容', noteAction: '' });
      if (tab === this.current) this.renderInfo();
      return;
    }
    if (rev && rev === tab.data?.rev && !tab.note) return;
    if (tab.viewer?.manual) {
      Object.assign(tab, { note: '文件已更新', noteAction: '重新读取' });
      if (tab === this.current) this.renderInfo();
    } else if (tab === this.current && this.open) this.refresh(tab);
    else tab.stale = true;
  }

  async refresh(tab) {
    tab.stale = false;
    if (tab.status !== 'ready' || !tab.viewer?.update) { this.read(tab); return; }
    if (tab.refreshing) { tab.again = true; return; }
    tab.refreshing = true;
    try {
      const data = await call('files.read', { path: tab.path });
      if (tab.closed) return;
      if (data.format !== tab.data.format) { this.read(tab); return; }
      const same = data.rev === tab.data.rev;
      Object.assign(tab, { data, note: '', noteAction: '' });
      if (!same) await tab.viewer.update({ ...tab, data });
    } catch (err) {
      // 更新没读到时保留现在的内容，只加一条提示。
      Object.assign(tab, { note: err.code === 'not_found' ? '文件已被移动或删除，下面是最后一次读到的内容' : '文件有更新，但没有读到', noteAction: err.code === 'not_found' ? '' : '重试' });
    } finally {
      tab.refreshing = false;
    }
    if (tab === this.current) this.renderInfo();
    if (tab.again) { tab.again = false; this.refresh(tab); }
  }

  reload() {
    const t = this.current;
    if (t.pane) t.pane.reload();
    else if (t.viewer?.manual || !t.viewer) this.read(t);
    else this.refresh(t);
  }

  async run(method, done) {
    try {
      await call(method, method === 'clipboard.write' ? { text: this.current.path } : { path: this.current.path });
      if (done) toast(done);
    } catch (err) { toast(err.code === 'not_found' ? '文件不存在，可能已被移动或删除' : '没有成功，请重试'); }
  }

  onTabKey(e) {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    const i = this.tabs.indexOf(this.current) + (e.key === 'ArrowRight' ? 1 : -1);
    const next = this.tabs[(i + this.tabs.length) % this.tabs.length];
    this.select(next);
    $('#pTabs [aria-selected="true"]').focus();
  }
}

/** 放掉预览占的内存，标签和阅读位置留着，回来时重新读。 */
function release(tab) {
  if (tab.kind !== 'file' || tab.status === 'loading') return;
  tab.page.replaceChildren();
  Object.assign(tab, { status: 'new', viewer: null, data: null, stale: false, line: 0 });
}
