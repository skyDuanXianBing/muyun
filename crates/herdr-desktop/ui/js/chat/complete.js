// 输入时的补全：@ 引用项目里的文件，/ 选命令或技能。
// 焦点一直留在输入框里，当前项用 aria-activedescendant 告诉读屏软件。
import { $, esc, icon } from '../lib/dom.js';
import { call } from '../bridge/index.js';

const LIMIT = 40;
const KIND = { command: '命令', skill: '技能' };

/** 光标前正在写的是不是 @路径 或 /命令。 */
export function tokenAt(text, caret, { files, slash }) {
  const before = text.slice(0, caret);
  const cmd = slash && /^\/(\S*)$/.exec(before);
  if (cmd) return { kind: 'slash', start: 0, query: cmd[1] };
  const at = files && /(^|[\s（(，。、；：“"'])@([^\s@]*)$/.exec(before);
  return at ? { kind: 'files', start: caret - at[2].length - 1, query: at[2] } : null;
}

function mark(text, query) {
  const i = query ? text.toLowerCase().indexOf(query.toLowerCase()) : -1;
  return i < 0 ? esc(text) : `${esc(text.slice(0, i))}<mark>${esc(text.slice(i, i + query.length))}</mark>${esc(text.slice(i + query.length))}`;
}

export class Completer {
  /** context() 返回 {projectId, sessionId?, source, files, slash}；onPick 在写进输入框后调用；onElsewhere(command) 处理不在输入框里用的命令。 */
  constructor(input, box, { context, onPick, onElsewhere }) {
    Object.assign(this, { input, box, context, onPick, onElsewhere, items: [], at: 0, serial: 0 });
    box.addEventListener('mousedown', (e) => e.preventDefault()); // 点选时不丢输入框焦点
    box.addEventListener('click', (e) => {
      if (e.target.closest('[data-again]')) { this.query(); return; }
      const row = e.target.closest('[data-i]');
      if (row) this.pick(Number(row.dataset.i));
    });
  }

  get open() { return !this.box.hidden; }

  update() {
    const token = this.input.selectionStart === this.input.selectionEnd ? tokenAt(this.input.value, this.input.selectionStart, this.context()) : null;
    if (!token) { this.closed = null; this.close(); return; }
    // 按过 Esc 的那一处不再弹，直到换一处。
    if (this.closed === `${token.kind}${token.start}`) return;
    const same = this.token?.kind === token.kind && this.token.start === token.start;
    if (same && this.token.query === token.query && this.open) return;
    this.token = token;
    if (token.kind === 'slash' && same && this.commands) this.show(this.match()); else this.query();
  }

  async query() {
    const { token } = this;
    const ticket = ++this.serial;
    const { projectId, sessionId, source } = this.context();
    if (!this.open) this.draw('loading');
    try {
      const reply = token.kind === 'files'
        ? await call('complete.files', { projectId, source, ...(sessionId ? { sessionId } : {}), query: token.query, limit: LIMIT })
        : await call('complete.slash', sessionId ? { sessionId } : { projectId, source });
      if (ticket !== this.serial || !this.token) return;
      if (token.kind === 'slash') { this.commands = reply.items; this.show(this.match()); } else this.show(reply.items);
    } catch {
      if (ticket === this.serial && this.token) { this.items = []; this.draw('error'); }
    }
  }

  /** 开头匹配的排在前面；说明里匹配的排在最后。 */
  match() {
    const q = this.token.query.toLowerCase();
    const rank = (c) => { const n = c.name.replace(/^\//, '').toLowerCase(); return n.startsWith(q) ? 0 : n.includes(q) ? 1 : (c.note || '').toLowerCase().includes(q) ? 2 : 3; };
    return this.commands.map((c) => [rank(c), c]).filter(([r]) => r < 3).sort((a, b) => a[0] - b[0] || (a[1].kind === 'skill') - (b[1].kind === 'skill')).map(([, c]) => c);
  }

  show(items) {
    this.items = items;
    this.at = 0;
    this.draw(items.length ? 'ready' : 'empty');
  }

  draw(state) {
    const files = this.token.kind === 'files';
    const { query } = this.token;
    const say = { loading: files ? '正在找文件' : '正在读取命令', empty: files ? '没有匹配的文件' : '没有匹配的命令', error: `${files ? '没读到文件列表' : '没读到命令列表'}<button class="link" data-again>重试</button>` }[state];
    let kind;
    this.box.innerHTML = say ? `<div class="none" role="status">${say}</div>` : `<div role="listbox" id="completeList" aria-label="${files ? '文件' : '命令和技能'}">${this.items.map((x, i) => {
      const head = !files && !query && x.kind !== kind ? `<div class="cap" role="presentation">${KIND[x.kind] || KIND.command}</div>` : '';
      kind = x.kind;
      const slashAt = x.path?.lastIndexOf('/') ?? -1;
      const body = files
        ? `${icon(x.kind === 'dir' ? 'folder' : 'read')}<span class="nm">${mark(x.name, query)}</span>${slashAt > 0 ? `<span class="dim cut">${esc(x.path.slice(0, slashAt))}</span>` : ''}`
        : `${icon(x.kind === 'skill' ? 'read' : 'slash')}<span class="nm">${mark(x.name, query)}${x.args ? ` <i>${esc(x.args)}</i>` : ''}</span><span class="dim cut">${esc(x.note || '')}</span>${x.opens ? `<span class="dim">${x.opens === 'new' ? '新会话' : '打开菜单'}</span>` : x.terminal ? '<span class="dim">到终端用</span>' : ''}`;
      return `${head}<div class="opt" role="option" id="opt-${i}" data-i="${i}" aria-selected="${i === this.at}">${body}</div>`;
    }).join('')}</div>`;
    this.box.hidden = false;
    // 上方放不下时改到下方（新会话页的输入框在屏幕中间）。
    const r = this.input.closest('.composer').getBoundingClientRect();
    this.box.classList.toggle('below', r.top - 60 < this.box.offsetHeight && innerHeight - r.bottom > r.top - 60);
    this.input.setAttribute('aria-expanded', 'true');
    this.point();
  }

  point() {
    if (!this.items.length) { this.input.removeAttribute('aria-activedescendant'); return; }
    for (const n of this.box.querySelectorAll('.opt')) n.setAttribute('aria-selected', String(Number(n.dataset.i) === this.at));
    this.input.setAttribute('aria-activedescendant', `opt-${this.at}`);
    $(`#opt-${this.at}`)?.scrollIntoView({ block: 'nearest' });
  }

  /** 处理了就返回 true。组字时一律不接管。 */
  onKey(e) {
    if (!this.open || e.isComposing || e.keyCode === 229) return false;
    if (e.key === 'Escape') { this.closed = `${this.token.kind}${this.token.start}`; this.close(); }
    else if (!this.items.length) return false;
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { this.at = (this.at + (e.key === 'ArrowDown' ? 1 : -1) + this.items.length) % this.items.length; this.point(); }
    else if ((e.key === 'Enter' || e.key === 'Tab') && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) this.pick(this.at);
    else return false;
    e.preventDefault();
    e.stopPropagation();
    return true;
  }

  pick(i) {
    const chosen = this.items[i];
    const { start, query, kind } = this.token;
    if (!chosen) return;
    const { input } = this;
    if (kind === 'slash' && (chosen.terminal || chosen.opens)) {
      // 只去掉正在写的命令，后面已经写好的留着。
      input.setRangeText('', start, start + query.length + 1, 'start');
      this.close();
      this.onElsewhere(chosen);
      return;
    }
    const more = kind === 'files' && chosen.kind === 'dir';
    const tail = input.value.slice(start + query.length + 1);
    const text = `${chosen.insert}${more || /^\s/.test(tail) ? '' : ' '}`;
    input.value = input.value.slice(0, start) + text + tail;
    const caret = start + text.length;
    input.setSelectionRange(caret, caret);
    input.focus();
    this.close();
    this.onPick(kind === 'slash' ? chosen : null);
  }

  close() {
    this.serial++;
    this.token = null;
    this.items = [];
    if (!this.open) return;
    this.box.hidden = true;
    this.commands = null;
    this.input.setAttribute('aria-expanded', 'false');
    this.input.removeAttribute('aria-activedescendant');
  }
}
