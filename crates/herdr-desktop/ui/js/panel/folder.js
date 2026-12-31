// 文件夹浏览：按层展开，按文件名搜索；项目在仓库的子目录里时可以往上看，最多到仓库根。
import { debounce, element, esc, icon } from '../lib/dom.js';
import { baseName, dirName } from '../lib/format.js';
import { iconFor } from '../lib/file-types.js';
import { call } from '../bridge/index.js';
import { explain } from '../errors.js';

const LIMIT = 200;

export class FolderView {
  constructor(tab) {
    this.home = tab.path;
    this.root = tab.path;
    this.top = tab.top && tab.path.startsWith(`${tab.top.replace(/\/$/, '')}/`) ? tab.top : tab.path; // 不是上级就不理会
    this.projectId = tab.projectId;
    this.open = new Set();
    this.dirs = new Map(); // 路径 → {status, entries, truncated, error}
    this.query = '';
    this.el = element(`<div class="d-box"><label class="d-find">${icon('search')}<input type="search" placeholder="按文件名搜索" aria-label="按文件名搜索" autocomplete="off" spellcheck="false"></label><div class="d-list" role="tree" aria-label="文件夹内容"></div></div>`);
    this.input = this.el.querySelector('input');
    this.list = this.el.querySelector('.d-list');
    this.input.addEventListener('input', () => {
      this.query = this.input.value.trim();
      if (!this.query) this.found = null;
      this.render();
      this.search(this.query);
    });
    this.el.addEventListener('keydown', (e) => this.onKey(e));
    this.search = debounce((q) => this.find(q), 120);
    this.load(this.root);
  }

  /** 换到上级或回到项目文件夹。 */
  go(path) {
    if (path !== this.home && !(path === this.top || path.startsWith(`${this.top}/`))) return;
    const from = this.root;
    this.root = path;
    Object.assign(this, { query: '', found: null });
    this.input.value = '';
    if (from.startsWith(`${path}/`)) for (let p = from; p !== path; p = dirName(p)) this.open.add(p); // 往上走时，原来看的那层还展开着
    for (const p of [path, ...this.open]) if (p === path || p.startsWith(`${path}/`)) if (this.dirs.get(p)?.status !== 'ready') this.load(p);
    this.render();
    (this.list.querySelector('.d-up') || this.list.querySelector('.d-row'))?.focus();
  }

  where() {
    if (this.query || this.top === this.home) return '';
    const up = this.root === this.top ? '' : `<button class="d-row d-up" role="treeitem" aria-level="1" data-do="d-go" data-path="${esc(dirName(this.root))}" title="${esc(dirName(this.root))}">${icon('up')}<span class="cut">上一级：${esc(baseName(dirName(this.root)))}</span></button>`;
    const home = this.root === this.home ? '' : `<button class="d-row d-up" role="treeitem" aria-level="1" data-do="d-go" data-path="${esc(this.home)}" title="${esc(this.home)}">${icon('undo')}<span class="cut">回到项目文件夹：${esc(baseName(this.home))}</span></button>`;
    return up + home;
  }

  /** 读哪里。带上项目，宿主才知道按哪个项目的范围拦。 */
  scope(path) { return { path, ...(this.projectId ? { projectId: this.projectId } : {}) }; }

  focusSearch() { this.input.focus(); this.input.select(); }

  async load(path) {
    const old = this.dirs.get(path);
    const ticket = Symbol('list'); // 同一文件夹先后读两次时，只认后一次
    this.dirs.set(path, { ...old, status: 'loading', ticket });
    const put = (dir) => { if (this.dirs.get(path).ticket === ticket) this.dirs.set(path, dir); };
    this.render();
    try {
      const { entries, truncated } = await call('files.list', this.scope(path));
      put({ status: 'ready', entries, truncated });
    } catch (error) {
      put({ status: 'error', error });
    }
    this.render();
  }

  reload() {
    for (const path of [this.root, ...this.open]) this.load(path);
    if (this.query) this.find(this.query);
  }

  async find(query) {
    if (!query) return;
    let found;
    try { found = await call('files.search', { ...this.scope(this.root), query, limit: LIMIT }); } catch (error) { found = { error, entries: [] }; }
    if (query !== this.query) return;
    this.found = found;
    this.render();
  }

  toggle(path) {
    if (this.open.has(path)) this.open.delete(path);
    else {
      this.open.add(path);
      if (this.dirs.get(path)?.status !== 'ready') { this.load(path); return; }
    }
    this.render();
  }

  rows(path, level) {
    const dir = this.dirs.get(path);
    const line = (html, role = '') => `<div class="d-msg" style="--lv:${level}" ${role}>${html}</div>`;
    if (!dir || (dir.status === 'loading' && !dir.entries)) return line('正在读取', 'role="status"');
    if (dir.status === 'error') return line(`${esc(explain(dir.error, 'file'))}<button class="link" data-do="d-retry" data-path="${esc(path)}">重试</button>`);
    if (!dir.entries.length) return line('空文件夹');
    return dir.entries.map((e) => {
      const open = this.open.has(e.path);
      const isDir = e.kind === 'dir';
      return `<button class="d-row" role="treeitem" aria-level="${level + 1}" ${isDir ? `aria-expanded="${open}"` : ''} style="--lv:${level}" data-do="${isDir ? 'd-dir' : 'file'}" data-path="${esc(e.path)}" data-kind="${e.kind}" data-project="${esc(this.projectId)}" title="${esc(e.path)}">${isDir ? icon('chev', 'chev') : '<i class="pad"></i>'}${icon(isDir && open ? 'folder-open' : iconFor(e.path, e.kind))}<span class="cut">${esc(e.name)}</span></button>${isDir && open ? this.rows(e.path, level + 1) : ''}`;
    }).join('') + (dir.truncated ? line('文件太多，只列出了前面一部分，可以搜索文件名') : '');
  }

  results() {
    const { found, query } = this;
    if (!found) return '<div class="d-msg" role="status">正在搜索</div>';
    if (found.error) return '<div class="d-msg">搜索没有成功，请重试</div>';
    if (!found.entries.length) return '<div class="d-msg">没有匹配的文件</div>';
    return found.entries.map((e) => {
      const at = e.name.toLowerCase().indexOf(query.toLowerCase());
      const name = at < 0 ? esc(e.name) : `${esc(e.name.slice(0, at))}<mark>${esc(e.name.slice(at, at + query.length))}</mark>${esc(e.name.slice(at + query.length))}`;
      const where = dirName(e.path).slice(this.root.length + 1);
      return `<button class="d-row" role="treeitem" data-do="file" data-path="${esc(e.path)}" data-kind="${e.kind}" data-project="${esc(this.projectId)}" title="${esc(e.path)}">${icon(iconFor(e.path, e.kind))}<span class="cut" style="flex:none;max-width:70%">${name}</span><span class="in cut">${esc(where)}</span></button>`;
    }).join('') + (found.truncated ? `<div class="d-msg">只显示前 ${LIMIT} 个，请写得更具体</div>` : '');
  }

  render() {
    const path = document.activeElement?.closest?.('.d-row')?.dataset.path;
    const { scrollTop } = this.list;
    this.list.innerHTML = this.query ? this.results() : this.where() + this.rows(this.root, 0);
    this.list.scrollTop = scrollTop;
    if (path) this.list.querySelector(`.d-row[data-path="${CSS.escape(path)}"]`)?.focus({ preventScroll: true });
  }

  onKey(e) {
    if (e.isComposing || e.keyCode === 229) return;
    const rows = [...this.list.querySelectorAll('.d-row')];
    const row = e.target.closest('.d-row');
    const i = rows.indexOf(row);
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (e.key === 'ArrowUp' && i <= 0) { this.input.focus(); return; }
      rows[Math.min(rows.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1))]?.focus();
    } else if (row && e.key === 'ArrowRight' && row.getAttribute('aria-expanded') === 'false') this.toggle(row.dataset.path);
    else if (row && e.key === 'ArrowLeft') {
      if (row.getAttribute('aria-expanded') === 'true') this.toggle(row.dataset.path);
      else rows.find((r) => r.dataset.path === dirName(row.dataset.path))?.focus();
    } else if (e.key === 'Enter' && e.target === this.input && this.query) rows[0]?.click();
    else if (e.key === 'Escape' && this.query) { e.stopPropagation(); this.input.value = ''; this.query = ''; this.found = null; this.render(); this.input.focus(); }
  }
}
