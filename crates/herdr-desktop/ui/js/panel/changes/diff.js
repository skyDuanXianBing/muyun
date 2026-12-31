// 一个文件的差异：行号、增删底色、行内意见。长差异分段放置，只排版可见的段。
import { element, esc, icon } from '../../lib/dom.js';
import { lineName, locate } from './comments.js';

const PART = 200;
const WIDE = /[\u1100-\uffff]/g;

/** 统一差异文本 → 行。kind：h 段头，p 新增，m 删除，c 没变，n 说明。 */
export function parseDiff(diff) {
  const rows = [];
  let a = 0, b = 0;
  const lines = diff.replace(/\r\n/g, '\n').split('\n');
  if (lines.at(-1) === '') lines.pop();
  for (const line of lines) {
    const head = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@ ?(.*)$/.exec(line);
    if (head) { a = Number(head[1]); b = Number(head[2]); rows.push({ kind: 'h', text: head[3], from: b }); continue; }
    const text = line.slice(1);
    if (line[0] === '+') rows.push({ kind: 'p', b: b++, text });
    else if (line[0] === '-') rows.push({ kind: 'm', a: a++, text });
    else if (line[0] === '\\') rows.push({ kind: 'n', text: '文件末尾没有换行' });
    else rows.push({ kind: 'c', a: a++, b: b++, text });
  }
  return rows;
}

const SAY = { p: '新增', m: '删除', c: '没变' };
const canNote = (row) => Boolean(row && SAY[row.kind]);

export class DiffView {
  /** options：{label, comments() → 这个文件的意见, onSave(row, text, old?), onRemove(comment), onSide(left) 横向滚到哪了} */
  constructor(options) {
    Object.assign(this, options);
    this.rows = [];
    this.cursor = -1;
    this.editing = null; // {row, comment?, text}
    this.el = element(`<div class="p-view diffs" tabindex="0" role="region" aria-label="${esc(this.label)}"><div class="d-lost"></div><div class="d-body"></div><button class="d-add" tabindex="-1" aria-hidden="true" title="写意见">${icon('plus')}</button><span class="sr" aria-live="polite"></span></div>`);
    [this.lost, this.body, this.add, this.live] = this.el.children;
    this.el.addEventListener('pointermove', (e) => this.onMove(e));
    this.el.addEventListener('pointerleave', () => { this.add.classList.remove('on'); });
    this.el.addEventListener('scroll', () => { this.add.classList.remove('on'); this.el.classList.toggle('shifted', this.el.scrollLeft > 0); this.onSide(this.el.scrollLeft); }, { passive: true });
    this.add.addEventListener('click', () => this.write(this.hover));
    this.el.addEventListener('keydown', (e) => this.onKey(e));
    this.el.addEventListener('click', (e) => this.onClick(e));
    this.el.addEventListener('input', (e) => { if (this.editing) { this.editing.text = e.target.value; this.fit(e.target); } });
    this.size = new ResizeObserver(() => this.el.style.setProperty('--see', `${this.el.clientWidth}px`));
    this.size.observe(this.el);
  }

  destroy() { this.size.disconnect(); }

  get lineHeight() { return this.height ||= parseFloat(getComputedStyle(this.body).lineHeight); }

  draw(diff) {
    this.rows = parseDiff(diff);
    this.cursor = -1;
    this.editing = null;
    let last = 1, widest = 0;
    for (const r of this.rows) {
      last = Math.max(last, r.a || 0, r.b || 0);
      if (r.text.length > widest / 2) widest = Math.max(widest, r.text.length + (r.text.match(WIDE)?.length || 0));
    }
    this.digits = String(last).length;
    this.body.style.minWidth = `calc(${Math.min(widest, 4000) + 1 + this.digits * 2 + 1}ch + 56px)`;
    this.lost.style.minWidth = this.body.style.minWidth; // 同宽，里面的意见卡横向滚动时才留得住
    this.place();
    this.body.innerHTML = Array.from({ length: Math.ceil(this.rows.length / PART) }, (_, i) => `<div class="d-part" data-part="${i}" style="--n:${Math.min(PART, this.rows.length - i * PART)}">${this.partHtml(i)}</div>`).join('');
    this.drawLost();
  }

  /** 每条意见落在哪一行。 */
  place() {
    this.notes = new Map();
    this.gone = [];
    for (const c of this.comments()) {
      const at = locate(c, this.rows);
      if (at < 0) { this.gone.push(c); continue; }
      c.line = c.old ? this.rows[at].a : this.rows[at].b; // 行号跟着内容走，发出去的才是现在的行号
      this.notes.set(at, [...(this.notes.get(at) || []), c]);
    }
  }

  partHtml(part) {
    const end = Math.min(this.rows.length, (part + 1) * PART);
    let out = '', from = part * PART;
    for (let i = from; i < end; i++) {
      const cards = this.cardsHtml(i);
      if (!cards && i < end - 1) continue;
      out += this.linesHtml(from, i + 1) + cards;
      from = i + 1;
    }
    return out;
  }

  linesHtml(from, to) {
    let no = '', tx = '';
    const pad = (n) => String(n || '').padStart(this.digits);
    // 按连续的同色行合并，不删掉屏外文字，查找、框选和复制仍可跨越整份差异。
    const signs = { p: '+', m: '−', c: ' ' };
    for (let i = from; i < to; i++) {
      const r = this.rows[i];
      const sign = signs[r.kind];
      if (sign && this.rows.length > PART) {
        let end = i + 1;
        while (end < to && this.rows[end].kind === r.kind) end++;
        if (end - i >= 8) {
          const lines = [];
          for (let j = i; j < end; j++) {
            const row = this.rows[j];
            no += `${pad(row.a)} ${pad(row.b)}\n`;
            lines.push(sign + row.text);
          }
          tx += `<span class="${r.kind}" data-lines="${lines.length}" style="height:auto">${esc(lines.join('\n'))}</span>`;
          i = end - 1;
          continue;
        }
      }
      no += `${r.kind === 'h' ? '' : `${pad(r.a)} ${pad(r.b)}`}\n`;
      tx += `<span class="${r.kind}">${sign ? sign + esc(r.text) : r.kind === 'h' ? `第 ${r.from} 行起${r.text ? `　${esc(r.text)}` : ''}` : esc(r.text)}</span>`;
    }
    // <pre> 开头的第一个换行会被浏览器去掉，补一个，行号才对得上。
    return `<div class="d-lines" data-from="${from}"><pre class="no" aria-hidden="true">\n${no}</pre><pre class="tx">${tx}</pre></div>`;
  }

  cardsHtml(i) {
    const { editing } = this;
    const cards = (this.notes.get(i) || []).map((c) => (editing?.comment === c ? '' : `<div class="d-note"><p>${esc(c.text)}</p><span class="acts"><button class="icon-btn" data-note="edit" data-id="${c.id}" aria-label="改这条意见" title="改">${icon('edit')}</button><button class="icon-btn" data-note="remove" data-id="${c.id}" aria-label="删掉这条意见" title="删掉">${icon('trash')}</button></span></div>`));
    if (editing?.row === i) cards.push(`<div class="d-note write"><textarea rows="2" aria-label="对${esc(this.nameOf(i))}的意见" placeholder="写意见，最后一起放进输入框">${esc(editing.text)}</textarea><div class="do"><button class="btn small" data-note="cancel">取消</button><button class="btn small primary" data-note="save">保存</button></div></div>`);
    return cards.join('');
  }

  nameOf(i) { const r = this.rows[i]; return r.kind === 'm' ? `原第 ${r.a} 行` : `第 ${r.b} 行`; }

  drawLost() {
    this.lost.innerHTML = this.gone.map((c) => `<div class="d-note"><div><b>${lineName(c)}的内容已经变了</b><p>${esc(c.text)}</p></div><span class="acts"><button class="icon-btn" data-note="remove" data-id="${c.id}" aria-label="删掉这条意见" title="删掉">${icon('trash')}</button></span></div>`).join('');
  }

  // 只有键盘逐行定位才需要独立元素。展开命中的那一小段，最多 PART 行。
  lineElement(box, index) {
    let at = Number(box.dataset.from);
    for (const el of box.querySelector('.tx').children) {
      const count = Number(el.dataset.lines) || 1;
      if (index < at + count) {
        if (count === 1) return el;
        const lines = el.textContent.split('\n').map((text) => {
          const line = document.createElement('span');
          line.className = el.className;
          line.textContent = text;
          return line;
        });
        el.replaceWith(...lines);
        return lines[index - at];
      }
      at += count;
    }
  }

  /** 只重画这一行所在的那一段。 */
  redraw(...rows) {
    this.place();
    for (const part of new Set(rows.filter((i) => i >= 0).map((i) => Math.floor(i / PART)))) {
      const box = this.body.children[part];
      if (box) box.innerHTML = this.partHtml(part);
    }
    this.drawLost();
  }

  /* ---------- 指到哪一行 ---------- */
  onMove(e) {
    const box = e.target.closest('.d-lines');
    if (this.add.contains(e.target)) return;
    if (!box) { this.add.classList.remove('on'); return; }
    const i = Number(box.dataset.from) + Math.floor((e.clientY - box.getBoundingClientRect().top) / this.lineHeight);
    if (!canNote(this.rows[i])) { this.add.classList.remove('on'); return; }
    this.hover = i;
    this.add.style.top = `${this.topOf(i)}px`;
    this.add.style.left = `${this.el.scrollLeft + 4}px`;
    this.add.classList.add('on');
  }

  boxOf(i) {
    const boxes = this.body.children[Math.floor(i / PART)]?.querySelectorAll('.d-lines') || [];
    return [...boxes].findLast((n) => Number(n.dataset.from) <= i);
  }
  topOf(i) {
    const box = this.boxOf(i);
    return box.getBoundingClientRect().top - this.el.getBoundingClientRect().top + this.el.scrollTop + (i - Number(box.dataset.from)) * this.lineHeight;
  }

  /** 键盘：↑↓ 逐行走，回车写意见。 */
  onKey(e) {
    if (e.target.matches('textarea')) {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); this.cancel(); }
      if (e.key === 'Enter' && e.metaKey) { e.preventDefault(); this.save(); }
      return;
    }
    if (e.target !== this.el || e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === 'Enter' && canNote(this.rows[this.cursor])) { e.preventDefault(); this.write(this.cursor); return; }
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    let i = this.cursor < 0 ? this.firstSeen() - step : this.cursor;
    do i += step; while (this.rows[i] && !canNote(this.rows[i]));
    if (this.rows[i]) this.point(i);
  }

  firstSeen() {
    const top = this.el.getBoundingClientRect().top;
    const box = [...this.body.querySelectorAll('.d-lines')].find((n) => n.getBoundingClientRect().bottom > top);
    return box ? Number(box.dataset.from) + Math.max(0, Math.floor((top - box.getBoundingClientRect().top) / this.lineHeight)) : 0;
  }

  point(i) {
    this.body.querySelector('.here')?.classList.remove('here');
    this.cursor = i;
    const top = this.topOf(i), { el, lineHeight: h } = this;
    if (top < el.scrollTop + h) el.scrollTop = top - h * 2;
    else if (top > el.scrollTop + el.clientHeight - h * 2) el.scrollTop = top - el.clientHeight + h * 3;
    const box = this.boxOf(i);
    this.lineElement(box, i).classList.add('here');
    const r = this.rows[i];
    this.live.textContent = `${this.nameOf(i)}，${SAY[r.kind]}：${r.text.trim() || '空行'}`;
  }

  /* ---------- 写意见 ---------- */
  get busy() { return Boolean(this.editing?.text.trim()); }

  write(i, old = null) {
    const before = this.editing?.row ?? -1;
    if (this.busy && this.editing.comment !== old) this.commit();
    this.editing = { row: i, comment: old, text: old?.text || '' };
    this.redraw(before, i);
    const box = this.body.querySelector('.d-note.write textarea');
    this.fit(box);
    box.focus({ preventScroll: true });
    this.reveal(box.parentElement);
    this.add.classList.remove('on');
  }

  /** 只上下滚，横向停在用户原来的位置。 */
  reveal(node) {
    const { el } = this, a = node.getBoundingClientRect(), b = el.getBoundingClientRect();
    if (a.top < b.top) el.scrollTop -= b.top - a.top + 6;
    else if (a.bottom > b.bottom) el.scrollTop += a.bottom - b.bottom + 6;
  }

  fit(box) { box.style.height = 'auto'; box.style.height = `${Math.min(box.scrollHeight + 2, 200)}px`; }

  commit() {
    const { row, comment, text } = this.editing;
    this.editing = null;
    this.onSave(this.rows[row], text.trim(), comment);
    return row;
  }
  save() { if (!this.busy) return; const row = this.commit(); this.redraw(row); this.back(row); }
  cancel() { const { row } = this.editing; this.editing = null; this.redraw(row); this.back(row); }
  back(row) { this.el.focus({ preventScroll: true }); this.point(row); }

  onClick(e) {
    const button = e.target.closest('[data-note]');
    if (!button) return;
    const { note, id } = button.dataset;
    if (note === 'save') { this.save(); return; }
    if (note === 'cancel') { this.cancel(); return; }
    const c = this.comments().find((x) => x.id === id);
    const row = [...this.notes].find(([, list]) => list.includes(c))?.[0] ?? -1;
    if (note === 'edit') { this.write(row, c); return; }
    this.onRemove(c);
    this.redraw(row);
    if (row >= 0) this.back(row); else this.el.focus({ preventScroll: true });
  }
}
