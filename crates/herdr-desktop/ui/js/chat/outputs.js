// 工具的完整输出：点了才读，每次一段，收起就停。只按纯文本显示，读到的内容只在内存里。
// 约定见 bridge.md「聊天里查看原图和完整工具输出」。
import { call } from '../bridge/index.js';
import { explain } from '../errors.js';
import { element, esc, nextFrame } from '../lib/dom.js';
import { size } from '../lib/format.js';
import { store } from '../store.js';
import { helpFor } from './originals.js';

const encoder = new TextEncoder();

export const hasOutput = (c) => Boolean(store.capabilities.messageOutput && c.outputRef);

export class Outputs {
  constructor(where) {
    this.where = where;
    this.open = new Map(); // 引用 → 正在看的全文。行被回收再回来时接着用
  }

  destroy() {
    this.closed = true;
    for (const it of this.open.values()) it.run = null;
    this.open.clear();
  }

  /** 摘要下面的一行操作；已经打开的换成全文。 */
  place(row, c, at) {
    const it = this.open.get(c.outputRef);
    const brief = row.querySelector('.out');
    const bar = element('<div class="out-bar"></div>');
    bar.output = it || { ref: c.outputRef, at, bytes: c.originalBytes, brief, bar };
    if (it) { brief.replaceWith(it.body); Object.assign(it, { brief, bar }); requestAnimationFrame(() => { it.body.scrollTop = it.top; }); }
    row.append(bar);
    this.paint(bar.output);
  }

  paint(it) {
    const { bar, state, error } = it;
    const total = Number.isSafeInteger(it.bytes) ? size(it.bytes) : '';
    const button = (act, label) => `<button class="link" data-do="output" data-id="${act}">${label}</button>`;
    const fold = button('fold', '收起全文');
    const part = `未读完，已读 ${size(it.read || 0)}${total ? `，共 ${total}` : ''}`;
    const html = !state ? button('more', `查看完整输出${total ? `（${total}）` : ''}`)
      : state === 'loading' ? `<span role="status">正在读取，已读 ${size(it.read)}${total ? `，共 ${total}` : ''}</span>${fold}`
        : state === 'done' ? `<span role="status">已读完，共 ${total}</span>${fold}`
          : state === 'failed' ? `<span class="bad" role="alert">${part}。${esc(explain(error, 'output'))}</span>${helpFor(error).replace('class="btn" data-again', 'class="link" data-do="output" data-id="more"').replace('class="btn"', 'class="link"')}${fold}`
            : `<span role="status">${part}</span>${button('more', '继续读')}${button('all', '全部读完')}${fold}`;
    const inside = bar.contains(document.activeElement);
    bar.innerHTML = html;
    if (inside) bar.querySelector('button')?.focus({ preventScroll: true });
  }

  act(name, bar) {
    const it = bar.output;
    if (name === 'fold') this.fold(it);
    else if (it.state !== 'loading') this.load(it, name === 'all');
  }

  fold(it) {
    it.run = null;
    this.open.delete(it.ref);
    it.body?.replaceWith(it.brief);
    Object.assign(it, { state: '', body: null, tail: null, next: undefined, read: 0, error: null });
    this.paint(it);
  }

  /** 折叠了外面的那一层：停下，已读的留着。 */
  pause(details) { for (const bar of details.querySelectorAll('.out-bar')) bar.output.run = null; }

  async load(it, all) {
    const run = it.run = Symbol('read');
    const { sessionId, binding } = this.where();
    Object.assign(it, { state: 'loading', error: null, read: it.read || 0 });
    this.paint(it);
    try {
      do {
        if (!binding) throw { code: 'binding_stale' };
        const { text, totalBytes, next } = await call('message.output', { sessionId, binding, ...it.at, outputRef: it.ref, ...(it.next === undefined ? {} : { cursor: it.next }) });
        if (this.closed || it.run !== run) break;
        if (this.where().binding !== binding) throw { code: 'binding_stale' };
        // 中途变了，或者读完了数目对不上，都不能当成全文。
        const read = it.read + encoder.encode(text).length;
        if ((it.read && it.bytes !== totalBytes) || (next === undefined ? read !== totalBytes : read >= totalBytes || next === it.next)) throw { code: 'history_stale' };
        this.append(it, text);
        Object.assign(it, { read, bytes: totalBytes, next, state: next === undefined ? 'done' : 'loading' });
        this.paint(it);
        await nextFrame();
      } while (all && it.state === 'loading' && it.run === run && it.body.isConnected);
    } catch (error) {
      if (it.run === run) Object.assign(it, { state: 'failed', error });
    }
    if (this.closed || (it.run && it.run !== run)) return; // 收起后又点开了，由新的那次接着管
    if (it.state === 'loading') it.state = it.read ? 'part' : '';
    this.paint(it);
  }

  /** 第一段替换摘要。整行的部分各成一块，屏幕外的不排版；没换行的尾巴接着往后写。 */
  append(it, text) {
    if (!it.body) {
      it.body = element('<div class="out full" tabindex="0" role="region" aria-label="完整输出"></div>');
      it.body.addEventListener('scroll', () => { if (it.body?.isConnected) it.top = it.body.scrollTop; }, { passive: true });
      it.top = 0;
      it.brief.replaceWith(it.body);
      this.open.set(it.ref, it);
    }
    const cut = text.lastIndexOf('\n') + 1;
    if (!it.tail) it.body.append(it.tail = document.createElement('div'));
    if (!cut) { it.tail.append(text); return; }
    it.tail.append(text.slice(0, cut));
    it.tail.className = 'part';
    it.body.append(it.tail = document.createElement('div'));
    it.tail.append(text.slice(cut));
  }
}
