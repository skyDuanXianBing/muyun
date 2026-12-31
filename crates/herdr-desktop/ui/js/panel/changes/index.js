// 看改动：没提交的文件列表和逐文件的差异。宽的时候并排，窄的时候一次看一个。
import { call, on, send } from '../../bridge/index.js';
import { ask } from '../../dialog.js';
import { explain } from '../../errors.js';
import { baseName, dirName, size } from '../../lib/format.js';
import { element, esc, icon, statusIcon, toast } from '../../lib/dom.js';
import { store } from '../../store.js';
import { comment, commentsOf, compose, follow } from './comments.js';
import { DiffView } from './diff.js';

const GROUPS = [
  { area: 'conflict', name: '有冲突' }, { area: 'unstaged', name: '没暂存' },
  { area: 'untracked', name: '新文件' }, { area: 'staged', name: '已暂存' },
];
const WORD = { modified: '修改', added: '新增', deleted: '删除', renamed: '改名', type: '类型变了' };
const keyOf = (f) => `${f.area}:${f.path}`;
const itemOf = ({ path, area, rev }) => ({ path, area, rev });
const plusMinus = (f) => (f.added === undefined && f.removed === undefined ? '' : `<span class="pm" aria-label="增加 ${f.added || 0} 行，删除 ${f.removed || 0} 行"><span class="a">+${f.added || 0}</span><span class="b">−${f.removed || 0}</span></span>`);
const can = (name) => Boolean(store.capabilities[name]);
const stageable = (area) => area === 'unstaged' || area === 'untracked';

export class ChangesView {
  /** hooks：{compose(text), openFile(path, projectId)} */
  constructor(tab, hooks) {
    Object.assign(this, { projectId: tab.projectId, hooks, files: [], status: 'loading', picked: null, sides: new Map() }); // sides：每个文件横向看到哪
    this.el = element(`<div class="c-box"><div class="c-list" role="group" aria-label="改动的文件"><div class="c-head"></div><div class="c-note" role="status"></div><div class="c-files"></div></div>
      <div class="c-diff"><div class="c-head"></div><div class="c-note" role="status"></div><div class="c-stage"></div></div><div class="c-foot" hidden></div></div>`);
    const q = (s) => this.el.querySelector(s);
    Object.assign(this, { head: q('.c-list .c-head'), note: q('.c-list .c-note'), listEl: q('.c-files'), diffHead: q('.c-diff .c-head'), diffNote: q('.c-diff .c-note'), stage: q('.c-stage'), foot: q('.c-foot') });
    this.listEl.addEventListener('keydown', (e) => this.onKey(e));
    this.off = on('changes.changed', (e) => { if (e.projectId === this.projectId) { if (this.shown) this.load(); else this.stale = true; } });
    this.load();
  }

  get comments() { return commentsOf(this.projectId); }
  get entry() { return this.files.find((f) => keyOf(f) === this.picked); }

  /** 只在看得见的时候让宿主盯着仓库。 */
  setShown(on) {
    if (this.shown === on) return;
    this.shown = on;
    send('changes.watch', { projectId: on ? this.projectId : null });
    if (on && this.seen) this.load();
    this.seen = true;
  }

  destroy() { this.setShown(false); this.off(); this.diff?.destroy(); this.closed = true; }

  /* ---------- 列表 ---------- */
  async load(note = '') {
    const ticket = this.ticket = Symbol('list');
    if (this.status !== 'ready') { this.status = 'loading'; this.render(); }
    try {
      const data = await call('changes.list', { projectId: this.projectId });
      if (this.ticket !== ticket || this.closed) return;
      Object.assign(this, { files: data.files, branch: data.branch, total: data.total, outside: data.outsideTotal || 0, truncated: data.truncated, status: 'ready', error: null, say: note });
      follow(this.comments, this.files);
    } catch (err) {
      if (this.ticket !== ticket || this.closed) return;
      // 刷新没成功时保留已经看到的列表。
      if (this.status === 'ready' && err.code !== 'not_repo') this.say = '刚才没能更新这份列表';
      else Object.assign(this, { status: 'error', error: err, files: [] });
    }
    this.render();
    this.refreshDiff();
  }

  reload() { this.status = this.status === 'ready' ? 'ready' : 'new'; this.shownRev = null; this.load(); }

  put(el, html) {
    if (el.shownHtml === html) return;
    const key = el.contains(document.activeElement) && document.activeElement.dataset.key;
    el.shownHtml = html;
    el.innerHTML = html;
    if (key) (el.querySelector(`[data-key="${CSS.escape(key)}"]`) || el.querySelector('button'))?.focus({ preventScroll: true });
  }

  button(act, id, name, glyph, extra = '') { return `<button class="icon-btn" data-do="pane" data-act="${act}" data-id="${esc(id)}" data-key="${esc(`${act}-${id}`)}" aria-label="${esc(name)}" title="${esc(name)}"${extra}>${icon(glyph)}</button>`; }

  actionsOf(f, extra) {
    const name = baseName(f.path), id = keyOf(f), off = this.working ? ' disabled' : '';
    return `${can('changesRevert') && stageable(f.area) ? this.button('revert', id, f.area === 'untracked' ? `删除 ${name}` : `还原 ${name}`, f.area === 'untracked' ? 'trash' : 'undo', extra + off) : ''}${can('changesStage') && stageable(f.area) ? this.button('stage', id, `暂存 ${name}`, 'plus', extra + off) : ''}${can('changesStage') && f.area === 'staged' ? this.button('unstage', id, `取消暂存 ${name}`, 'minus', extra + off) : ''}`;
  }

  render() {
    const { files, status } = this;
    const marked = new Map();
    for (const c of this.comments) marked.set(keyOf(c), (marked.get(keyOf(c)) || 0) + 1);
    this.put(this.head, `<span class="c-title">${this.branch ? `${icon('branch')}<span class="cut" title="${esc(this.branch)}">${esc(this.branch)}</span>` : '<span>没提交的改动</span>'}${status === 'ready' ? `<span class="n">${this.total ?? files.length} 个文件</span>` : ''}</span>${this.button('reload', '', '重新读取', 'reload')}`);
    const outside = status === 'ready' && this.outside ? `<div class="p-note">仓库里这个文件夹以外还有 ${this.outside} 个改动，不在这里显示</div>` : '';
    this.put(this.note, (this.say ? `<div class="p-note">${esc(this.say)}</div>` : '') + outside);
    if (status === 'loading') { this.put(this.listEl, `<div class="p-load" aria-busy="true"><div class="now" role="status">${statusIcon('running')}正在读取改动</div>${[70, 84, 58].map((w) => `<i class="sk" style="width:${w}%"></i>`).join('')}</div>`); }
    else if (status === 'error') this.put(this.listEl, this.error.code === 'not_repo' ? stateHtml('这个项目没有用 Git', '用 Git 记录以后，这里会列出还没提交的改动。') : stateHtml('没能读取改动', explain(this.error, 'changes'), 'reload'));
    else if (!files.length) this.put(this.listEl, stateHtml('没有未提交的改动', 'agent 或你改了文件以后，会出现在这里。'));
    else this.put(this.listEl, GROUPS.map(({ area, name }) => {
      const list = files.filter((f) => f.area === area);
      if (!list.length) return '';
      const all = list.length > 1 && !this.truncated;
      const off = this.working ? ' disabled' : '';
      return `<section class="c-group" aria-label="${name}"><div class="c-cap"><span>${name}</span><span class="n">${list.length}</span>${all && can('changesRevert') && stageable(area) ? `<button class="link" data-do="pane" data-act="revert-all" data-id="${area}" data-key="ra-${area}"${off}>${area === 'untracked' ? '全部删除' : '全部还原'}</button>` : ''}${all && can('changesStage') && area !== 'conflict' ? `<button class="link" data-do="pane" data-act="${area === 'staged' ? 'unstage' : 'stage'}-all" data-id="${area}" data-key="sa-${area}"${off}>${area === 'staged' ? '全部取消' : '全部暂存'}</button>` : ''}</div>${list.map((f) => {
        const dir = dirName(f.path), id = keyOf(f);
        return `<div class="c-row${this.picked === id ? ' on' : ''}"><button class="go" data-do="pane" data-act="pick" data-id="${esc(id)}" data-key="${esc(`f-${id}`)}"${this.picked === id ? ' aria-current="true"' : ''} title="${esc(f.from ? `${f.from} → ${f.path}` : f.path)}"><span class="nm cut">${esc(baseName(f.path))}</span><span class="dir cut">${dir === '/' || dir === '.' || !f.path.includes('/') ? '' : esc(dir)}</span>${marked.get(id) ? `<span class="n">${icon('note')}${marked.get(id)}<span class="sr">条意见</span></span>` : ''}<span class="w ${f.status}">${WORD[f.status] || '修改'}</span>${plusMinus(f)}</button><span class="acts">${this.actionsOf(f, ' tabindex="-1"')}</span></div>`;
      }).join('')}</section>`;
    }).join('') + (this.truncated ? `<p class="c-more">一共 ${this.total} 个文件，这里只列出前 ${files.length} 个。</p>` : ''));
    this.renderFoot();
  }

  renderFoot() {
    const n = this.comments.length;
    this.foot.hidden = !n;
    const lost = this.comments.filter((c) => !this.files.some((f) => f.path === c.path)).length;
    this.put(this.foot, n ? `<span class="cut">${n} 条意见${lost && this.status === 'ready' ? `，${lost} 条对应的改动已经没有了` : ''}</span><button class="btn small" data-do="pane" data-act="drop-notes" data-key="drop">清空</button><button class="btn small primary" data-do="pane" data-act="compose" data-key="compose">放进输入框</button>` : '');
  }

  /** 和左栏一样：↑↓ 走行，→ 到这一行的动作，← 回来。 */
  onKey(e) {
    if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey || !e.target.matches('button')) return;
    const row = e.target.closest('.c-row');
    const rows = [...this.listEl.querySelectorAll('.c-row .go')];
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    let to;
    if (step) to = rows[row ? rows.indexOf(row.querySelector('.go')) + step : 0];
    else if (row && (e.key === 'ArrowRight' || e.key === 'ArrowLeft')) { const all = [...row.querySelectorAll('button:not(:disabled)')]; to = all[all.indexOf(e.target) + (e.key === 'ArrowRight' ? 1 : -1)]; }
    if (!to) return;
    e.preventDefault();
    to.focus();
  }

  /* ---------- 差异 ---------- */
  pick(id) {
    this.picked = id;
    this.shownRev = null;
    this.render();
    this.refreshDiff();
  }

  back() {
    const was = this.picked;
    this.picked = null;
    this.render();
    this.refreshDiff();
    this.listEl.querySelector(`[data-key="${CSS.escape(`f-${was}`)}"]`)?.focus();
  }

  renderDiffHead() {
    const f = this.entry;
    const at = this.files.indexOf(f);
    this.put(this.diffHead, f ? `${this.button('back', '', '回到文件列表', 'left')}<span class="c-title"><span class="cut mono" title="${esc(f.path)}"><bdi>${esc(f.path)}</bdi></span>${plusMinus(f)}</span>${this.button('step', '-1', '上一个文件', 'up', at > 0 ? '' : ' disabled')}${this.button('step', '1', '下一个文件', 'down', at < this.files.length - 1 ? '' : ' disabled')}${this.actionsOf(f, '')}${f.file ? this.button('open', f.file, '打开文件', 'read') : ''}` : '');
  }

  refreshDiff() {
    if (this.rereading) return;
    const f = this.entry;
    this.el.classList.toggle('one', Boolean(f));
    this.renderDiffHead();
    if (!f) {
      const gone = this.picked && this.status === 'ready';
      if (gone && this.diff?.busy) { this.put(this.diffNote, '<div class="p-note">这个文件的改动已经没有了，正在写的意见还在。</div>'); this.el.classList.add('one'); return; }
      this.picked = null;
      this.show(this.status === 'ready' && this.files.length ? stateHtml('选一个文件看改动', '') : '');
      return;
    }
    if (this.shownRev === `${this.picked}\n${f.rev}`) return;
    // 正在写意见时不把内容换掉，让用户自己决定什么时候更新。
    if (this.diff?.busy && this.shownKey === this.picked) { this.put(this.diffNote, `<div class="p-note">这个文件又变了<button class="link" data-do="pane" data-act="again" data-key="again">更新内容</button></div>`); return; }
    this.loadDiff(f);
  }

  show(content) {
    this.diff?.destroy();
    this.diff = null;
    this.shownRev = this.shownKey = null;
    this.put(this.diffNote, '');
    if (typeof content === 'string') this.stage.innerHTML = content;
  }

  async loadDiff(f, again = false) {
    const ticket = this.reading = Symbol('diff');
    const same = this.shownKey === this.picked;
    const top = same && this.diff ? this.diff.el.scrollTop : 0;
    const slow = setTimeout(() => { if (!same) this.show(`<div class="p-load" aria-busy="true"><div class="now" role="status">${statusIcon('running')}正在读取 ${esc(baseName(f.path))}</div>${[92, 74, 84].map((w) => `<i class="sk" style="width:${w}%"></i>`).join('')}</div>`); }, 120);
    const mine = () => this.reading === ticket && !this.closed;
    try {
      const { rev, diff, binary } = await call('changes.diff', { projectId: this.projectId, ...itemOf(f) });
      if (!mine()) return;
      if (rev !== f.rev) throw { code: 'changes_stale' };
      if (binary) this.show(stateHtml('这不是文字文件', `不能逐行比较${f.size ? `，现在的大小是 ${size(f.size)}` : ''}。`, f.file ? 'open' : '', f.file));
      else if (!diff) this.show(stateHtml('内容没有变', f.from ? `只是从 ${esc(f.from)} 改了名字。` : '可能只改了文件的权限或类型。'));
      else {
        this.show();
        this.diff = new DiffView({
          label: `${baseName(f.path)} 的改动`,
          comments: () => this.comments.filter((c) => c.path === f.path && c.area === this.entry?.area),
          onSave: (row, text, old) => { if (old) old.text = text; else this.comments.push(comment(this.entry || f, row, text)); this.render(); },
          onRemove: (c) => { this.comments.splice(this.comments.indexOf(c), 1); this.render(); },
          onSide: (left) => this.sides.set(f.path, left),
        });
        this.stage.replaceChildren(this.diff.el);
        this.diff.draw(diff);
        this.diff.el.scrollTo(this.sides.get(f.path) || 0, top);
      }
      this.shownRev = `${this.picked}\n${f.rev}`;
      this.shownKey = this.picked;
    } catch (err) {
      if (!mine()) return;
      // 读的时候文件又变了：换成最新的再读一次，还不行就告诉用户。
      if (err.code === 'changes_stale' && !again) {
        this.rereading = true;
        await this.load();
        this.rereading = false;
        if (mine() && this.entry) this.loadDiff(this.entry, true); else this.refreshDiff();
        return;
      }
      const title = { changes_stale: '这个文件一直在变', too_large: '改动太大', not_found: '这个改动已经没有了' }[err.code] || '没能读取这个改动';
      this.show(stateHtml(title, `${explain(err, 'changes')}${err.code === 'too_large' && err.size ? `（${size(err.size)}）` : ''}`, err.code === 'too_large' ? (f.file ? 'open' : '') : 'again', f.file));
      this.shownRev = `${this.picked}\n${f.rev}`;
    } finally { clearTimeout(slow); }
  }

  /* ---------- 动作 ---------- */
  act(name, id) {
    const one = () => this.files.filter((f) => keyOf(f) === id);
    const group = () => this.files.filter((f) => f.area === id);
    switch (name) {
      case 'reload': this.reload(); break;
      case 'pick': this.pick(id); break;
      case 'back': this.back(); break;
      case 'step': { const next = this.files[this.files.indexOf(this.entry) + Number(id)]; if (next) this.pick(keyOf(next)); break; }
      case 'again': this.shownRev = null; if (this.diff) this.diff.editing = null; if (this.entry) this.loadDiff(this.entry); break;
      case 'open': this.hooks.openFile(id, this.projectId); break;
      case 'stage': this.change('stage', one()); break;
      case 'unstage': this.change('unstage', one()); break;
      case 'stage-all': this.change('stage', group()); break;
      case 'unstage-all': this.change('unstage', group()); break;
      case 'revert': this.revert(one()); break;
      case 'revert-all': this.revert(group()); break;
      case 'compose': this.compose(); break;
      case 'drop-notes': this.dropNotes(); break;
      default:
    }
  }

  async revert(files) {
    if (!files.length) return;
    const fresh = files[0].area === 'untracked';
    const name = files.length === 1 ? `“${baseName(files[0].path)}”` : `这 ${files.length} 个文件`;
    const text = fresh ? `${files.length === 1 ? '它' : '它们'}从没被 Git 记录过，还原就是删掉文件。会移到废纸篓。` : '没暂存的改动会丢掉，找不回来。已经暂存的部分不受影响。';
    if (await ask({ title: `${fresh ? '删除' : '还原'}${name}？`, text, list: files.map((f) => f.path), action: fresh ? '移到废纸篓' : '还原', danger: true })) this.change('revert', files, { confirm: true });
  }

  async change(kind, files, extra = {}) {
    if (!files.length || this.working) return;
    const at = this.files.indexOf(this.entry);
    const moved = files.some((f) => keyOf(f) === this.picked) && this.entry.path;
    this.working = true;
    this.render();
    this.renderDiffHead();
    let say = '';
    try {
      const { failed = [] } = await call(`changes.${kind}`, { projectId: this.projectId, items: files.map(itemOf), ...extra }) || {};
      if (failed.length) say = `${failed.length} 个文件没有成功：${failed.slice(0, 3).map((x) => x.path).join('、')}${failed.length > 3 ? ' 等' : ''}。${explain(failed[0], 'changes')}`;
    } catch (err) { say = explain(err, 'changes'); }
    this.working = false;
    if (this.closed) return;
    await this.load(say);
    if (say) toast(say);
    // 正在看的文件换了一侧就跟过去；没有了就看它原来位置上的下一个。
    if (moved && !this.entry) {
      const next = this.files.find((f) => f.path === moved) || (this.el.clientWidth >= 860 ? this.files[Math.min(at, this.files.length - 1)] : null);
      if (next) this.pick(keyOf(next)); else this.back();
    }
  }

  compose() {
    if (this.diff?.busy) { this.diff.save(); }
    this.hooks.compose(compose(this.comments, store.project(this.projectId)?.name || ''));
    this.comments.length = 0;
    this.afterNotes();
  }

  async dropNotes() {
    const n = this.comments.length;
    if (!await ask({ title: `清空 ${n} 条意见？`, text: '清空后找不回来。', action: '清空', danger: true })) return;
    this.comments.length = 0;
    this.afterNotes();
  }

  afterNotes() {
    this.render();
    if (this.diff) this.diff.redraw(...this.diff.notes.keys());
  }
}

const stateHtml = (title, text, act = '', id = '') => `<div class="p-state" role="status"><h2>${title}</h2>${text ? `<p>${text}</p>` : ''}${act ? `<div class="do"><button class="btn${act === 'open' ? '' : ' primary'}" data-do="pane" data-act="${act}" data-id="${esc(id || '')}" data-key="state">${act === 'open' ? '打开文件' : '重试'}</button></div>` : ''}</div>`;
