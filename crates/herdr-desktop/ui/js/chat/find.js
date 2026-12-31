// 聊天内查找。先找已读到的消息，再往前翻；按“条”计数，文字高亮只画在看得见的行上。
import { errorText } from './source-error.js';
import { $, debounce, element, icon } from '../lib/dom.js';

const ENOUGH = 50; // 找到这么多条就先停，用户继续往前时再翻
const texts = new WeakMap();
const paintable = Boolean(globalThis.CSS?.highlights && globalThis.Highlight);

/** 消息里看得到的文字。去掉 Markdown 记号，搜“重要的事”也能找到“**重要**的事”。 */
function textOf(message) {
  const mark = JSON.stringify(message.blocks).length;
  const old = texts.get(message);
  if (old?.mark === mark) return old.text;
  const text = message.blocks.map((b) => {
    if (b.type === 'text') return b.md.replace(/\]\([^)\n]*\)/g, '').replace(/[*`[]|~~/g, '');
    if (b.type === 'plain' || b.type === 'notice') return b.text;
    if (b.type === 'interrupted') return '已中断';
    if (b.type === 'error') return errorText(b);
    if (b.type === 'files') return b.files.map((f) => f.path).join('\n');
    return '';
  }).join('\n').toLowerCase();
  texts.set(message, { mark, text });
  return text;
}

/** 一行里所有匹配的位置。文字可能跨几个标签，先拼起来再对回去。 */
function rangesIn(row, query) {
  const nodes = [];
  let all = '';
  const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT, (n) => (n.parentElement.closest('button, .katex-mathml, .sr') ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT));
  while (walker.nextNode()) { nodes.push([walker.currentNode, all.length]); all += walker.currentNode.data; }
  const low = all.toLowerCase();
  if (low.length !== all.length) return [];
  const where = (pos, end) => { const i = nodes.findLastIndex(([, from]) => (end ? from < pos : from <= pos)); return [nodes[i][0], pos - nodes[i][1]]; };
  const out = [];
  for (let at = low.indexOf(query); at >= 0; at = low.indexOf(query, at + query.length)) {
    const range = new Range();
    range.setStart(...where(at, false));
    range.setEnd(...where(at + query.length, true));
    out.push(range);
  }
  return out;
}

export class Finder {
  constructor(view, onClose) {
    Object.assign(this, { view, onClose, query: '', hits: [], now: null, want: ENOUGH });
    this.bar = element(`<div class="find-bar" role="search" aria-label="在聊天里查找">${icon('search')}<input type="text" id="findText" placeholder="在聊天里查找" aria-label="在聊天里查找" autocomplete="off" spellcheck="false">
      <span class="say" role="status"></span><button class="icon-btn" data-find="-1" aria-label="上一条（更早）" title="上一条 ↩">${icon('up')}</button><button class="icon-btn" data-find="1" aria-label="下一条（更新）" title="下一条 ⇧↩">${icon('down')}</button><button class="icon-btn" data-find="close" aria-label="关闭查找" title="关闭">${icon('x')}</button></div>`);
    this.input = $('input', this.bar);
    const typed = debounce(() => this.search(this.input.value), 100);
    this.input.addEventListener('input', typed);
    this.bar.addEventListener('keydown', (e) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Escape') { e.stopPropagation(); this.close(); }
      if (e.key === 'Enter' && e.target === this.input) { e.preventDefault(); if (this.input.value.trim().toLowerCase() !== this.query) this.search(this.input.value); else this.step(e.shiftKey ? 1 : -1); }
    });
    this.bar.addEventListener('click', (e) => { const to = e.target.closest('[data-find]')?.dataset.find; if (to === 'close') this.close(); else if (to === 'retry') this.dig(); else if (to) this.step(Number(to)); });
    view.host.append(this.bar);
    this.show();
  }

  focus() { this.input.focus(); this.input.select(); }

  close() {
    if (this.closed) return;
    this.closed = true;
    this.bar.remove();
    if (paintable) { CSS.highlights.delete('found'); CSS.highlights.delete('found-now'); }
    this.onClose();
  }

  get data() { return this.view.data; }

  search(text) {
    this.query = text.trim().toLowerCase();
    this.want = ENOUGH;
    this.now = null;
    this.collect();
    if (this.hits.length) this.go(this.hits.at(-1));
    this.show();
    this.paint();
    this.dig();
  }

  collect() { this.hits = this.query ? this.data.messages.filter((m) => textOf(m).includes(this.query)).map((m) => m.id) : []; }

  /** 往前翻，直到够多或到头。 */
  async dig() {
    if (this.digging) return;
    this.digging = true;
    this.data.pageError = null;
    while (!this.closed && this.query && this.data.before && this.data.binding && !this.data.pageError && this.hits.length < this.want) {
      this.show();
      if (this.data.paging) await new Promise((r) => setTimeout(r, 30)); else await this.data.older();
      this.collect();
      if (!this.now && this.hits.length) this.go(this.hits.at(-1));
    }
    this.digging = false;
    if (!this.closed) { this.show(); this.paint(); }
  }

  step(by) {
    if (!this.hits.length) return;
    const i = this.hits.indexOf(this.now) + by;
    if (i < 0 && this.data.before) { // 更早的还没翻完，先翻再走
      this.want = this.hits.length + ENOUGH;
      const was = this.now;
      this.dig().then(() => { const at = this.hits.indexOf(this.now); if (this.now === was && at > 0) this.go(this.hits[at - 1]); });
      return;
    }
    this.go(this.hits[(i + this.hits.length) % this.hits.length]);
  }

  go(id) {
    this.now = id;
    const { list } = this.view;
    list.reveal(id);
    this.show();
    // 消息可能很长，再滚到匹配的那一处。
    const row = list.row(id);
    const range = row && rangesIn(row, this.query)[0];
    if (range) {
      const r = range.getBoundingClientRect(), box = this.view.scroller.getBoundingClientRect();
      if (r.height && (r.top < box.top + 70 || r.bottom > box.bottom - 60)) list.reveal(id, r.top - row.getBoundingClientRect().top - 140);
    }
    this.paint();
  }

  /** 新消息、流式更新或滚动之后。 */
  refresh() {
    if (!this.query) return;
    this.pending ||= setTimeout(() => { this.pending = 0; if (this.closed) return; this.collect(); this.show(); this.paint(); }, 120);
  }

  paint() {
    if (!paintable || this.closed) return;
    const all = [], now = [];
    if (this.query) for (const [id, row] of this.view.list?.rows || []) (id === this.now ? now : all).push(...rangesIn(row, this.query));
    CSS.highlights.set('found', new Highlight(...all));
    CSS.highlights.set('found-now', new Highlight(...now));
  }

  show() {
    const { hits, query, digging, data } = this;
    const i = hits.indexOf(this.now);
    const say = !query ? '' : hits.length ? `${i >= 0 ? `第 ${i + 1} 条，` : ''}共 ${hits.length}${data.before ? '+' : ''} 条` : digging ? '正在往前找' : data.before ? '' : '没有找到';
    const html = data.pageError && query ? '更早的没读到<button class="link" data-find="retry">重试</button>' : say;
    const box = $('.say', this.bar);
    if (box.innerHTML !== html) box.innerHTML = html;
    for (const b of this.bar.querySelectorAll('[data-find="1"], [data-find="-1"]')) b.disabled = !hits.length;
  }
}
