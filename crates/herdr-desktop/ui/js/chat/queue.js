// 输入框上方的排队列表：撤回、改内容、上下移、暂停的原因和继续；还有没发出就不见了的那几条。
// 内容以宿主给的 queue 为准，这里只画和分派。正在改的文字存在 live.editing，列表重画时接着用。
import { explain } from '../errors.js';
import { esc, icon, statusIcon } from '../lib/dom.js';

const WORD = { queue: '排队中', steer: '插话' };
const TERM = '<button class="link" data-do="view" data-id="term">去终端看</button>';
// [为什么停下, 要不要去终端]
const PAUSED = {
  manual_input: ['你在终端里输入过内容', true],
  terminal_draft: ['终端里还有没发的内容', true],
  blocked: ['它在等你确认', true],
  source_error: ['上一轮出错了'],
  quota: ['额度用完了'],
  stopped: ['你停止了上一轮'],
  binding_stale: ['这个窗格换过会话', true],
  composer_unrecognized: ['终端里开着别的界面', true],
  uncertain: ['不确定上一条有没有发出，先核对，免得重复', true],
  status_unknown: ['看不出它现在的状态', true],
  handoff: ['后台刚刚更新过'],
  unavailable: ['后台没有响应'],
  option_gone: ['命令有变动，撤回后重新选择'],
};
const pausedOf = (list) => list.find((q) => q.pausedReason)?.pausedReason;
const nameOf = (q) => q.text || `${q.attachments || 1} 个附件`;

function rowHtml(q, i, list, editing) {
  const busy = q.state === 'sending' || q.doing;
  const text = nameOf(q);
  const short = esc(text.slice(0, 40));
  if (editing?.id === q.id) {
    return `<div class="queue-row editing"><textarea rows="1" data-key="qe-${esc(q.id)}" aria-label="修改排队的消息，回车保存"${editing.saving ? ' disabled' : ''}></textarea>
      <button class="link" data-do="queue-cancel"${editing.saving ? ' disabled' : ''}>取消</button><button class="link" data-do="queue-save"${editing.saving ? ' disabled' : ''}>${editing.saving ? '正在保存' : '保存'}</button></div>`;
  }
  const button = (act, on, name, tip, at = act) => (on ? `<button class="icon-btn" data-do="queue-${act}" data-id="${esc(q.id)}" data-key="q-${act}-${esc(q.id)}" aria-label="${name}：${short}" title="${tip}"${busy ? ' disabled' : ''}>${icon(at)}</button>` : '');
  const say = q.doing || (q.state === 'sending' ? '正在发送' : q.delivery === 'steer' ? WORD.steer : q.pausedReason ? '' : WORD.queue); // 暂停时上面那行已经说了
  return `<div class="queue-row">${busy ? statusIcon('running') : icon(q.delivery === 'steer' ? 'steer' : 'clock')}<span class="cut" title="${esc(q.text)}">${esc(text)}</span>${q.text && q.attachments ? `<span class="n">${icon('clip')}${Number(q.attachments)}</span>` : ''}${say ? `<span class="n">${say}</span>` : ''}${
    button('up', q.movable && list[i - 1]?.movable, '上移', '上移')}${button('down', q.movable && list[i + 1]?.movable, '下移', '下移')}${
    button('edit', q.editable, '修改', '修改')}${button('undo', q.removable, '撤回', '撤回，放回输入框')}</div>`;
}

export function queueHtml({ waiting, editing, resuming, lost }) {
  const reason = pausedOf(waiting);
  const [why, term] = Object.hasOwn(PAUSED, reason) ? PAUSED[reason] : ['排队暂停了', true];
  const paused = reason ? `<div class="queue-why" role="status">${icon('info')}<span>已暂停：${why}</span>${term ? TERM : ''}${
    waiting[0].resumable ? `<button class="link" data-do="queue-resume" data-id="${esc(waiting[0].id)}" data-key="q-resume"${resuming ? ' disabled' : ''}>${resuming ? '正在继续' : '继续发送'}</button>` : ''}</div>` : '';
  const list = waiting.length ? `<section class="queue" aria-label="排队的消息">${paused}${waiting.map((q, i) => rowHtml(q, i, waiting, editing)).join('')}</section>` : '';
  const gone = lost.length ? `<section class="queue unsent" aria-label="没有发出的消息"><div class="queue-why" role="alert">${icon('info')}<span>这 ${lost.length} 条没有发出，已经不在队列里了</span><button class="icon-btn" data-do="queue-forget" aria-label="不用了，关闭" title="不用了">${icon('x')}</button></div>${lost.map((q) =>
    `<div class="queue-row"><span class="cut" title="${esc(q.text)}">${esc(nameOf(q))}</span><button class="link" data-do="queue-back" data-id="${esc(q.clientId)}" data-key="q-back-${esc(q.clientId)}">放回输入框</button></div>`).join('')}</section>` : '';
  return gone + list;
}

export class QueueBar {
  /** put(html) 只在内容变了才重画；restore(draft) 放回输入框；note(文字, 要不要给终端按钮)。 */
  constructor(box, live, { put, restore, note }) {
    Object.assign(this, { box, live, put, restore, note });
    box.oninput = (e) => { if (live.editing && e.target.matches('textarea')) { live.editing.text = e.target.value; this.fit(e.target); } };
    box.addEventListener('compositionstart', () => { this.composing = true; });
    box.addEventListener('compositionend', () => { this.composing = false; this.render(); });
    box.onkeydown = (e) => this.onKey(e);
  }

  get area() { return this.box.querySelector('textarea'); }
  fit(area) { area.style.height = 'auto'; area.style.height = `${Math.min(area.scrollHeight, 120)}px`; }

  render() {
    if (this.composing && this.area?.isConnected) return; // 正在选字，等选完再画
    this.composing = false;
    this.leave();
    const old = this.area;
    const caret = old && old === document.activeElement ? [old.selectionStart, old.selectionEnd] : null;
    this.put(queueHtml(this.live));
    const area = this.area;
    if (!area || area === old) return;
    area.value = this.live.editing.text;
    this.fit(area);
    if (caret && !area.disabled) { area.focus({ preventScroll: true }); area.setSelectionRange(...caret); }
  }

  /** 正在改的那条已经轮到它发了：改的内容没有生效，不能丢。 */
  leave() {
    const { editing } = this.live;
    if (!editing || editing.saving) return;
    const row = this.live.queue.find((q) => q.id === editing.id);
    if (row?.editable && row.text === editing.was && row.clientId === editing.clientId) return;
    this.live.editing = null;
    if (row?.editable) {
      // 其他窗口改的是同一条。保留用户的修改，但不能用旧编辑框覆盖新版本。
      const keep = editing.text.trim() && editing.text !== editing.was;
      if (keep) this.restore({ text: editing.text, files: [] });
      this.note(keep ? '这条消息已被修改。你改好的文字放回了输入框。' : '这条消息已被修改，请重新打开。');
    } else if (editing.text.trim() && editing.text !== editing.was) this.salvage(editing);
  }

  salvage({ text }) {
    this.restore({ text, files: [] });
    this.note('这条已经开始处理，修改没有生效。改好的文字放回了输入框。');
  }

  onKey(e) {
    if (!e.target.matches('textarea') || e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); this.cancel(); }
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); this.save(); }
  }

  edit(id) {
    const q = this.live.queue.find((x) => x.id === id);
    if (!q?.editable) return;
    this.live.editing = { id, clientId: q.clientId, text: q.text, was: q.text };
    this.render();
    this.area?.focus({ preventScroll: true });
    this.area?.setSelectionRange(q.text.length, q.text.length);
  }

  cancel() {
    const { id } = this.live.editing || {};
    this.live.editing = null;
    this.render();
    this.focus('edit', id);
  }

  async save() {
    const { editing } = this.live;
    if (!editing || editing.saving) return;
    const text = editing.text.trim();
    if (!text) { this.note('内容不能是空的。不想发了可以撤回。'); return; }
    if (text === editing.was) { this.cancel(); return; }
    this.note('');
    editing.saving = true;
    this.render();
    try {
      await this.live.change(editing.id, 'edit', { text, expectedText: editing.was });
      this.live.editing = null;
    } catch (err) {
      editing.saving = false;
      if (err.code === 'queue_gone') { this.live.editing = null; this.salvage(editing); } else this.note(explain(err, 'queue'));
    }
    this.render();
    if (this.live.editing) this.area?.focus({ preventScroll: true }); else this.focus('edit', editing.id);
  }

  focus(act, id) { this.box.querySelector(`[data-key="${CSS.escape(`q-${act}-${id}`)}"]:not(:disabled)`)?.focus({ preventScroll: true }); }

  async undo(id) {
    const gone = this.live.queue.find((q) => q.id === id)?.pausedReason === 'option_gone';
    const draft = await this.live.unqueue(id);
    if (!draft) return;
    this.restore(gone ? { ...draft, command: undefined } : draft); // 原来选的那条已经不能用
    if (gone) this.note('这条命令有变动。请删掉它，重新输入 / 选一次。');
  }

  /** 列表里的按钮。 */
  async act(name, id) {
    const { live } = this;
    if (name === 'edit') { this.edit(id); return; }
    if (name === 'cancel') { this.cancel(); return; }
    if (name === 'save') { this.save(); return; }
    if (name === 'forget') { live.forget(); return; }
    if (name === 'back') { const draft = live.forget(id); if (draft) this.restore(draft); return; }
    try {
      this.note('');
      if (name === 'resume') await live.resume(id);
      if (name === 'undo') { await this.undo(id); }
      if (name === 'up' || name === 'down') {
        const index = live.queue.findIndex((q) => q.id === id) + (name === 'up' ? -1 : 1);
        await live.change(id, 'move', { index });
        this.focus(name, id);
        if (!this.box.contains(document.activeElement)) this.focus(name === 'up' ? 'down' : 'up', id); // 到头了，焦点留在这一行
      }
    } catch (err) { this.note(explain(err, 'queue'), ['terminal_draft', 'blocked', 'composer_unrecognized', 'status_unknown'].includes(err.code)); }
  }
}
