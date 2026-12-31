// 聊天视图：把一份 Transcript 画进虚拟列表，接上输入框。
import { $, element, esc, icon, statusIcon } from '../lib/dom.js';
import { VirtualList } from '../lib/virtual-list.js';
import { call } from '../bridge/index.js';
import { seconds } from '../lib/format.js';
import { prepareMarkdown } from '../content/markdown.js';
import { ask } from '../dialog.js';
import { explain } from '../errors.js';
import { buildBlock, toggleDiff, updateBlock } from './blocks.js';
import { store } from '../store.js';
import { Composer, composerHtml } from './composer.js';
import { HistorySend } from './history-send.js';
import { KIND, currentOf, labelOf } from './controls.js';
import { loadDraft, lostNote, settleDoubt } from './draft-store.js';
import { draftOf, editKey, putBack, restoreIfEmpty, takeDraft } from './drafts.js';
import { Finder } from './find.js';
import { zoomOriginal } from '../zoom.js';
import { Originals } from './originals.js';
import { Outputs } from './outputs.js';
import { actsKey, actsOf, placeActs } from './message-acts.js';
import { failureHtml, noticeHtml, plainHtml } from './notice.js';
import { placeResend, resendable } from './source-error.js';
import { barred, ownerOf, paintBody, promptHtml, promptKey } from './prompt.js';
import { QueueBar } from './queue.js';
import { tasksHtml, tickTasks } from './tasks.js';
import { clickId, Transcript, UNPROVEN, unsure } from './transcript.js';

const NEAR_TOP = 1600;
const detailOf = () => (['brief', 'full'].includes(store.prefs.toolDetail) ? store.prefs.toolDetail : 'normal');

const SETTLED = 5000; // 毫秒。第一次答完后，真实强度可能晚一点才读到，这期间不急着改口说“未知”
const CHOICE = 6000; // 毫秒。要用户自己选的确认框刚弹出时，状态可能晚到，也可能在两个框之间闪一下空闲；过了这么久会话还不在等，才当它已经不在了
const placeholderOf = (state) => ({ waiting: '确认后会继续运行', running: '正在运行' }[state] || '继续对话');

function estimate(message) {
  let h = 24;
  for (const b of message.blocks) {
    if (b.type === 'text') h += b.md.length * 0.62 + (b.md.match(/\n/g)?.length || 0) * 12 + 26;
    else if (b.type === 'plain') h += Math.ceil(b.text.length / 40) * 26 + 18;
    else if (b.type === 'files') h += 44 + b.files.length * 41;
    else if (b.type === 'image') h += 120;
    else if (b.type === 'ask') h += 170;
    else if (b.type === 'error') h += 68;
    else h += 28;
    h += 16;
  }
  return h;
}

export class ChatView {
  /** options: {session, source:{id, model}, onSession, onOpen(session) 换到另一个会话, onTerminal() 去终端, onNew?() 去新会话页, copy(text)} */
  constructor(host, options) {
    Object.assign(this, options);
    this.host = host;
    this.data = Transcript.of(this.session.id);
    this.historySend = new HistorySend(this);
    this.scope = { projectId: this.session.projectId };
    this.queue = new Set();
    this.start();
  }

  async start() {
    this.renderShell();
    this.data.start(this);
    try { await prepareMarkdown(); } catch (err) { this.broken = err; }
    this.canRender = true;
    if (!this.closed) this.onState();
  }

  destroy() {
    this.closed = true;
    this.finder?.close();
    clearInterval(this.clock);
    cancelAnimationFrame(this.flushing);
    if (this.list) {
      this.data.anchor = this.list.stick ? null : this.list.anchor();
      this.list.destroy();
      this.originals.destroy();
      this.outputs.destroy();
    }
    this.data.stop();
  }

  /* ---------- 三种整屏状态：读取中、失败、正常 ---------- */
  onState() {
    if (this.closed) return;
    const { data } = this;
    if (data.session) this.onSession?.(data.session);
    const shown = data.historyRead && this.canRender ? 'ready' : data.status === 'error' ? 'error' : (data.status === 'ready' || data.messages.length || (data.rereading && this.composer)) && this.canRender ? 'ready' : 'loading';
    if (shown !== this.shown) {
      this.shown = shown;
      this.renderShell();
    }
    if (shown === 'ready') this.renderLive();
  }

  renderShell() {
    this.finder?.close();
    this.list?.destroy();
    this.originals?.destroy();
    this.outputs?.destroy();
    this.list = null;
    this.composer = null;
    this.waiting = this.promptId = this.liveOn = undefined;
    if (this.shown === 'ready') { this.renderReady(); return; }
    const unproven = this.shown === 'error' && UNPROVEN.has(this.data.error?.code);
    if (unproven && !this.data.terminalDraft && !this.session.firstPrompt) {
      this.host.innerHTML = '<div class="scroll"><div class="col"><div class="err" role="status"><h2>无法核实这个会话的记录</h2><p>会话还在终端里，不受影响。已经聊过的，点重试再核对一次；还没聊过的，先在终端里发第一句。</p><div class="do"><button class="btn primary" data-do="retry">重试</button><button class="btn" data-do="view" data-id="term">打开终端</button></div></div></div></div>';
      return;
    }
    if (unproven) {
      const title = this.data.terminalDraft ? '内容在终端输入框里，还没发送' : '第一句请在终端里发，之后就能在这里聊';
      this.host.innerHTML = `<div class="scroll"><div class="col"><div class="err" role="status"><h2>${title}</h2><div class="do"><button class="btn primary" data-do="view" data-id="term">打开终端</button></div></div></div></div>`;
      return;
    }
    if (this.shown === 'error') {
      this.host.innerHTML = `<div class="scroll"><div class="col"><div class="err" role="alert"><h2>没能读取这个会话的记录</h2><p>${esc(explain(this.data.error, 'session', this.session.source))}</p><div class="do"><button class="btn primary" data-do="retry">重试</button>${this.session.live ? '<button class="btn" data-do="view" data-id="term">打开终端</button>' : ''}</div></div></div></div>`;
      return;
    }
    const checking = this.session.provisional ? '正在核对这个会话的记录<button class="link" data-do="view" data-id="term">打开终端</button>' : '正在读取会话记录';
    this.host.innerHTML = `<div class="scroll" aria-busy="true"><div class="col load"><div class="now" role="status">${statusIcon('running')}${checking}</div>
      <i class="sk usr"></i><i class="sk" style="width:92%"></i><i class="sk" style="width:84%"></i><i class="sk" style="width:58%"></i><i class="sk gap" style="width:26%;height:16px"></i><i class="sk" style="width:88%"></i><i class="sk" style="width:72%"></i></div></div>`;
  }

  renderReady() {
    const { data } = this;
    this.host.innerHTML = `<div class="scroll" id="scroll" tabindex="-1"><div class="col log" id="log"><div id="older"></div><div id="rows"></div><div id="now"></div></div></div>
      <div class="dock"><div class="col" style="position:relative"><button class="to-end" data-do="end" id="toEnd" aria-label="回到底部" title="回到底部" hidden>${icon('down')}</button><span class="sr" id="dockSay" aria-live="assertive"></span><div id="prompt"></div><div id="historyStatus" role="status"></div><div id="dockNote"></div><div id="tasks"></div><div id="queue"></div><div id="editing"></div>${composerHtml({ placeholder: placeholderOf(this.session.state) })}</div></div>`;
    this.scroller = $('#scroll');
    const where = () => ({ sessionId: data.id, binding: data.binding });
    this.queueBar = new QueueBar($('#queue'), data.live, {
      put: (html) => this.put('#queue', html), note: (...a) => this.note(...a),
      restore: (draft) => { putBack(data.id, draft); if (this.closed || !this.composer) return; this.composer.reload(); this.composer.focus(); },
    });
    this.originals = new Originals(this.scroller, where);
    this.outputs = new Outputs(where);
    // 首次挂载先填好上下两块，再量消息。不对空列表触发布局和向前翻页。
    this.renderPaging();
    this.renderLive();
    this.list = new VirtualList(this.scroller, $('#rows'), {
      key: (m) => m.id,
      estimate,
      render: (m, prev) => this.renderRow(m, prev),
      update: (el, m, prev) => this.updateRow(el, m, prev),
      onRange: () => this.onRange(),
    });
    this.list.reset(data.messages, data.anchor);
    $('#rows').addEventListener('keydown', actsKey);
    this.composer = new Composer(this.draftKey, {
      onSend: (...a) => this.send(...a),
      onHeld: (adding) => this.sayHeld(adding),
      onError: (err) => this.note(explain(err, 'attachment')),
      onTerminal: (command) => this.offerTerminal(command),
      onNew: this.onNew,
      help: () => this.controlsHelp,
      onPicker: () => { if (store.capabilities.controlsRefresh) this.data.live.refresh(true); },
      context: () => this.scopeOf(),
      history: () => this.sent(),
    });
    this.composer.defer = (options) => this.historySend.defer(options);
    $('#prompt').addEventListener('keydown', (e) => promptKey(e, $('#prompt')));
    $('#prompt').addEventListener('input', (e) => { if (e.target.id === 'askText') this.onAnswerText(e.target); });
    this.renderEditing();
    this.deliveryChanged();
    this.bringBack();
    clearInterval(this.clock);
    this.clock = setInterval(() => this.tick(), 1000);
  }

  onRange() {
    const end = this.list.distanceToEnd();
    $('#toEnd').hidden = end < 120;
    this.onScrolled?.(this.scroller.scrollTop > 4);
    this.finder?.refresh();
    this.renderActs();
    if (this.scroller.scrollTop < NEAR_TOP && !this.data.pageError) this.data.older();
  }

  /* ---------- 行 ---------- */
  gap(message, prev) {
    if (!prev) return '';
    if (message.role === 'user') return prev.role === 'user' ? 'gap-s' : 'gap-l';
    return prev.role === 'user' ? 'gap-m' : 'gap-s';
  }

  context(message) {
    return { scope: this.scope, open: this.data.open, source: this.session.source, live: message.state === 'streaming', detail: detailOf(), messageId: message.id, originals: this.originals, outputs: this.outputs };
  }

  renderRow(message, prev) {
    const el = element(`<div data-id="${esc(message.id)}"></div>`);
    this.updateRow(el, message, prev);
    return el;
  }

  updateRow(el, message, prev) {
    el.className = `msg ${message.role === 'user' ? 'user' : ''} ${this.gap(message, prev)}`;
    this.fillRow(el, message);
  }

  /** 逐块对比，只换变了的块。 */
  fillRow(el, message) {
    const ctx = this.context(message);
    const blocks = [...el.children].filter((n) => n.blockData);
    el.classList.toggle('sending', message.state === 'sending');
    const shown = this.data.live.prompt ? message.blocks.filter((b) => b.type !== 'ask') : message.blocks;
    shown.forEach((block, i) => {
      const old = blocks[i];
      const text = JSON.stringify(block);
      if (old && old.blockText === text && old.blockLive === ctx.live) return;
      let node = old;
      if (!old || old.blockData.id !== block.id || !updateBlock(old, block, ctx)) {
        node = buildBlock(block, ctx);
        if (old) old.replaceWith(node); else el.insertBefore(node, el.acts || null);
      }
      node.blockText = text;
      node.blockLive = ctx.live;
    });
    blocks.slice(shown.length).forEach((n) => n.remove());
    el.querySelector(':scope > .sent-err, :scope > .now')?.remove();
    if (message.state === 'sending' && !this.data.resuming) el.append(element('<div class="now" role="status">正在发送</div>'));
    if (unsure(message) || (message.commandPending && !this.data.passed(message))) el.append(this.unsureRow(message));
  }

  /** 说不准有没有发出去：由用户决定。后面已经有新的消息时只留一行灰字。 */
  unsureRow(message) {
    const past = this.data.passed(message);
    const id = esc(message.id);
    const text = past ? '当时没能确认有没有发出' : message.commandPending ? '命令已送出，还没看到结果，请先看终端，不要重复点' : message.state === 'unseen' ? '还没看到它进入对话，可能没有送到，请先到终端看一下' : '未确认是否发出，文字可能还在终端输入框。打开终端核对，不要重复发送';
    return element(`<div class="sent-err${past ? ' past' : ''}"${past ? '' : ' role="alert"'}><span>${text}</span><button class="link" data-do="view" data-id="term">打开终端</button>${message.commandPending ? '' : `<button class="link" data-do="restore" data-id="${id}">放回输入框</button>`}${message.local ? `<button class="link" data-do="forget" data-id="${id}">不用了，移除</button>` : ''}</div>`);
  }

  /* ---------- 消息下面的操作 ---------- */
  get acting() { return { can: this.can, busy: Boolean(this.data.live.choosing) || ['running', 'waiting'].includes(this.session.state) || Boolean(this.data.starting || !this.data.binding || this.data.sending || this.data.turn || this.working) }; }

  renderActs() {
    if (!this.list || this.closed) return;
    const { messages } = this.data;
    const { acting } = this;
    $('#rows').classList.toggle('busy', acting.busy);
    for (let i = this.list.first; i < Math.min(this.list.last, messages.length); i++) {
      const row = this.list.row(messages[i].id);
      if (!row) continue;
      placeActs(row, actsOf(messages, i, acting), i === messages.length - 1);
      placeResend(row, this.canResend ? resendable(messages, i) : null);
    }
  }

  get canResend() { return !this.acting.busy && !this.data.editing && Boolean(this.composer) && !this.composer.readOnly; }

  /** 出错的那一轮再发一次。是新的一条消息，不动以前的记录，也不碰输入框里的草稿。 */
  resend(button) {
    const { messages } = this.data;
    const i = messages.findIndex((m) => m.id === button.closest('.msg').dataset.id);
    const said = i >= 0 && this.canResend && resendable(messages, i);
    if (!said) return;
    if (!said.files) { this.send(said.text, [], { text: said.text, files: [] }, {}); this.composer.focus(); return; }
    if (!restoreIfEmpty(this.draftKey, { text: said.text, files: [] })) { this.note('输入框里已有草稿，请先处理，或直接复制上面的文字。'); return; }
    this.composer.reload();
    this.composer.focus();
    this.note(`文字已放回输入框，原来的 ${said.files} 张图片要重新添加。`);
  }

  /** 点了某条消息下面的按钮。 */
  async act(name, button) {
    const { messages } = this.data;
    const row = button.closest('.msg');
    const i = messages.findIndex((m) => m.id === row.dataset.id);
    const target = i >= 0 && actsOf(messages, i, this.acting)?.[name];
    if (!target || (name !== 'copy' && this.acting.busy)) return;
    if (name === 'copy') {
      if (!await this.copy(target, '')) return;
      button.innerHTML = icon('check');
      $('#dockSay').textContent = '已复制';
      setTimeout(() => { button.innerHTML = icon('copy'); }, 1200);
    } else if (name === 'edit') this.beginEdit(target);
    else if (name === 'fork') this.rewind('message.fork', target, {}, '正在分出新会话');
    else if (await ask({ title: '重新生成这条回复？', text: this.lossText(i, '这条回复'), action: '重新生成' })) this.rewind('message.regenerate', target, { clientId: clickId(), confirm: true }, '正在重新生成');
  }

  lossText(i, what) {
    const after = this.data.messages.slice(i + 1).filter((m) => m.role === 'user').length;
    return `${what}${after ? `和后面的 ${after} 轮对话` : ''}会从这次对话里去掉。已经改过的文件不会还原。`;
  }

  /** 三种动作共用：执行、说明结果。成功返回 true。 */
  async rewind(method, target, extra, doing) {
    const { data } = this;
    if (this.working) return false;
    this.working = true;
    this.renderActs();
    this.put('#dockNote', `<div class="now" role="status">${statusIcon('running')}${doing}</div>`);
    let done = false, text = '', terminal = false;
    try {
      const reply = await call(method, { sessionId: data.id, binding: data.binding, messageId: target.id, point: target.point, ...extra });
      done = true;
      if (reply.status === 'uncertain') { text = '已经回到那一步，但不确定新消息有没有发出，请到终端看一下'; terminal = true; }
      if (reply.session && !this.closed && reply.session.id !== data.id) { this.working = false; this.note(''); this.onOpen(reply.session, reply); return true; }
    } catch (err) {
      text = explain(err, 'message');
      terminal = ['terminal_draft', 'blocked', 'timeout'].includes(err.code);
      if (['point_gone', 'binding_stale'].includes(err.code) && !this.closed) data.restart();
    }
    this.working = false;
    if (this.closed) return done;
    this.note(text, terminal);
    this.renderActs();
    return done;
  }

  /** 上次没发出去的文字放回输入框。 */
  async bringBack() {
    const { composer, draftKey: key } = this;
    await loadDraft(key);
    if (this.closed || this.composer !== composer || composer.key !== key) return;
    if (composer.input.value !== draftOf(key).text) composer.reload();
    const lost = lostNote(key);
    if (lost) this.note(lost);
    const doubt = await settleDoubt(key, (sent) => this.data.findSent(sent), '对话');
    if (!doubt || this.closed || !this.composer || this.composer.key !== key) return;
    await this.typed();
    this.reloadDraft();
    this.note(doubt, true);
  }

  /* ---------- 修改以前的消息：借用输入框，原来的草稿先放一边 ---------- */
  get draftKey() { return this.data.editing ? editKey(this.session.id) : this.session.id; }

  beginEdit(message) {
    if (this.data.editing) this.endEdit();
    const plain = message.blocks.filter((b) => b.type === 'plain').map((b) => b.text).join('\n');
    this.data.editing = { message, files: message.blocks.filter((b) => b.type === 'image').length };
    takeDraft(this.draftKey);
    draftOf(this.draftKey).text = plain;
    this.composer.use(this.draftKey);
    this.renderEditing();
    this.onLive();
    this.composer.focus();
  }

  endEdit() {
    if (!this.data.editing) return;
    takeDraft(this.draftKey);
    this.data.editing = null;
    if (this.closed || !this.composer) return;
    this.composer.use(this.draftKey);
    this.renderEditing();
    this.onLive();
    this.composer.focus();
  }

  renderEditing() {
    const { editing } = this.data;
    this.put('#editing', editing ? `<div class="editing-note">${icon('edit')}<span>正在修改以前的一条消息${editing.files ? `，原来的 ${editing.files} 个附件要重新添加` : ''}</span><button class="link" data-do="edit-cancel" data-key="edit-cancel">取消</button></div>` : '');
  }

  async sendEdit(text, files, draft) {
    const { message } = this.data.editing;
    const key = this.draftKey;
    const i = this.data.messages.findIndex((m) => m.id === message.id);
    const keep = () => { putBack(key, draft); if (!this.closed && this.composer) { this.composer.reload(); this.composer.focus(); } };
    if (i < 0) { this.data.editing = null; this.composer.use(this.draftKey); putBack(this.draftKey, draft); this.composer.reload(); this.renderEditing(); this.note('那条消息已经不在了，改好的文字留在输入框里'); return; }
    if (!await ask({ title: '从这条消息重新开始？', text: this.lossText(i, '原来这条消息、它的回复'), action: '重新发送' })) { keep(); return; }
    if (await this.rewind('message.edit', message, { clientId: clickId(), text, attachments: files.map((f) => f.id), confirm: true }, '正在重新发送')) this.endEdit(); else keep();
  }

  /** 详略变了：整个重画，位置和草稿都留着。 */
  redraw() {
    if (this.shown !== 'ready' || !this.list) return;
    this.data.anchor = this.list.stick ? null : this.list.anchor();
    this.renderShell();
  }

  /* ---------- Transcript 的通知 ---------- */
  onReplace(change) {
    if (this.list) this.list.mutate(change); else change();
    this.finder?.refresh();
  }

  /** 流式追加很密，合并到每帧一次。 */
  onChange(id) {
    this.queue.add(id);
    this.flushing ||= requestAnimationFrame(() => {
      this.flushing = 0;
      const ids = [...this.queue];
      this.queue.clear();
      if (!this.list) return;
      for (const key of ids) {
        const row = this.list.row(key);
        const message = this.data.byId.get(key);
        if (row && message) this.fillRow(row, message);
        this.list.touched(key);
      }
      this.finder?.refresh();
    });
  }

  onPaging() { this.renderPaging(); }

  renderPaging() {
    const box = $('#older');
    if (!box) return;
    const { data } = this;
    const html = data.pageError ? `<div class="older">更早的内容没有读到<button class="link" data-do="older">重试</button></div>`
      : data.before ? `<div class="older" role="status">${data.paging ? `${statusIcon('running')}正在读取更早的内容` : ''}</div>` : '';
    if (box.innerHTML === html) return;
    // 提示行的高度也会影响下面内容的位置。
    if (this.list) this.list.mutate(() => { box.innerHTML = html; }); else box.innerHTML = html;
  }

  renderLive() {
    const { session, data } = this;
    this.resuming = data.resuming;
    if (data.starting && session.state === 'waiting') data.awaitProof(); // 等用户在终端里处理的时间不算
    const unproven = Boolean(data.starting && data.unproven && session.live);
    const starting = data.starting && session.live && session.state !== 'waiting';
    const fetching = data.firstRead && !data.starting;
    const on = data.reopening || this.resuming || starting || session.state === 'running' || fetching;
    const now = $('#now');
    const text = data.reopening ? '正在重新打开' : fetching ? (data.error ? '暂时没有读到会话记录' : '正在读取会话记录') : this.resuming ? '正在恢复会话' : unproven ? '无法核实这个会话的记录' : starting ? '正在启动' : data.activity?.text || '正在处理';
    if (on !== this.liveOn || text !== this.liveText) {
      const html = fetching && data.error
        ? '<div class="now" role="status">首句已交给终端，暂时没有读到记录。请勿重复发送。<button class="link" data-do="retry">重新读取</button></div>'
        : unproven ? `<div class="now" role="status"><span>无法核实这个会话的记录。${data.messages.length ? '首句已交给终端，请勿重复发送。' : ''}终端里可能有登录、更新或确认要处理。</span><button class="link" data-do="retry">重试</button><button class="link" data-do="view" data-id="term">打开终端</button></div>`
        : on ? `<div class="now" role="status">${statusIcon('running')}<span>${esc(text)}</span><span class="sec-n"></span></div>` : '';
      if (this.list) this.list.mutate(() => { now.innerHTML = html; }); else now.innerHTML = html;
      this.liveOn = on;
      this.liveText = text;
      if (now !== $('#now')) return;
    }
    this.tick();
    this.renderActs();
    if (!this.composer) return;
    this.onLive();
    const { binding, sending, canSubmit, suggestion } = data;
    const readOnly = !(canSubmit ?? store.capabilities.submit);
    const launching = session.state === 'waiting' ? '处理完确认就能继续聊' : unproven ? '核实到记录后就能继续聊' : '正在启动，马上就能继续聊';
    const hold = this.historySend.sync();
    this.composer.setReadOnly(data.historyRead && (!binding || !session.live) ? '' : readOnly ? '暂不能发送消息，请切到终端操作' : data.starting ? launching : fetching || (!binding && !data.rereading) ? '正在核对会话' : '');
    const disabled = Boolean(sending || hold || (!binding && !data.historyRead));
    if (this.composer.sending !== disabled) this.composer.setSending(disabled);
    this.composer.setSuggestion(suggestion);
    if (this.held && this.heldWhy() !== this.held) { if ($('#dockNote').textContent.startsWith(this.held)) this.note(''); this.held = ''; }
    const waiting = session.state === 'waiting' && !data.live.prompt;
    const phase = unproven ? 'unproven' : data.starting ? 'starting' : '';
    if (data.starting && !session.live) {
      this.note('暂时没有连接到新会话，请在 Herdr 中核对，首句不会自动重发。');
    } else if (this.waiting !== waiting || this.wasPhase !== phase) {
      this.wasPhase = phase;
      this.waiting = waiting;
      if (data.live.choosing) this.askChoice();
      else if (waiting) this.put('#dockNote', failureHtml({ code: data.failure?.code === 'blocked' ? 'blocked' : 'awaiting' }, { can: this.can }));
      else if (this.kept && !data.starting) this.note(...this.kept);
      else if (!data.failure) this.note(phase === 'starting' ? '如需登录、更新或确认信任，请到终端处理' : '', phase === 'starting');
    }
  }

  /** 给输入框看的选项。从牧云新建时没选强度的，第一次答完之前读不到，写“默认”；读到了或答完以后就按读到的来。 */
  controlsNow() {
    const { data } = this;
    const { controls } = data.live;
    const row = store.session(this.session.id);
    if (!controls || !row?.effortLeft) return controls;
    if (controls.effort?.current) { row.effortLeft = false; return controls; }
    if (data.messages.some((m) => m.role === 'assistant' && m.state === 'done')) {
      if (!data.answeredAt) { data.answeredAt = Date.now(); setTimeout(() => data.live.changed(), SETTLED + 20); }
      if (Date.now() - data.answeredAt >= SETTLED) { row.effortLeft = false; return controls; }
    }
    return { ...controls, left: store.source(row.source).name };
  }

  /** 控制项、排队和确认框变了。 */
  onLive() {
    if (!this.composer || this.closed) return;
    const { session, data } = this;
    const { live } = data;
    const running = session.state === 'running';
    // 会话还在等就是没选完，这时读到的当前型号不作数。
    const { choosing } = live;
    if (choosing && session.state !== 'waiting' && (live.controls?.model?.current === choosing.id || Date.now() >= choosing.until)) { live.choosing = null; this.note(''); this.renderActs(); }
    if (running || session.state === 'waiting') data.turnSeen();
    this.composer.setLive({
      history: !session.live || data.resuming || data.historyRead && !data.binding,
      state: session.live ? session.state : undefined, behind: data.behind, controls: this.controlsNow(), setting: live.setting,
      stop: store.capabilities.stop || live.can('stop'), queue: live.can('queue') && !data.editing, steer: live.can('steer') && !data.editing,
      agent: session.source, model: session.model, placeholder: placeholderOf(session.state),
      ...(live.choosing ? { hold: true, stop: false, placeholder: '先选好模型再继续' } : {}), // 没有任务在跑，也先不往终端发
    });
    this.composer.setStopping(Boolean(data.stopping));
    this.put('#tasks', live.can('tasks') ? tasksHtml(live.tasks, Boolean(data.tasksOpen)) : '');
    this.queueBar.render();
    this.renderPrompt();
  }

  renderPrompt() {
    const { live } = this.data;
    const id = live.prompt?.id;
    const box = $('#prompt');
    const inside = box.contains(document.activeElement);
    const caret = document.activeElement?.id === 'askText' ? document.activeElement.selectionStart : -1;
    this.put('#prompt', promptHtml(live, this.session.source));
    if (live.prompt) paintBody(box, live, { scope: this.scope, open: this.data.open, source: this.session.source });
    if (caret >= 0) { const box2 = $('#askText'); if (box2 && !box2.disabled) { box2.focus(); box2.setSelectionRange(caret, caret); } }
    if (inside && !box.contains(document.activeElement)) (box.firstElementChild || this.composer.input).focus({ preventScroll: true });
    if (id === this.promptId) return;
    this.promptId = id;
    $('#dockSay').textContent = id ? `等待确认：${live.prompt.title}` : '';
    // 记录里的那张旧卡片和这里说的是同一件事，只留一张。
    const last = this.data.messages.findLast((m) => m.blocks.some((b) => b.type === 'ask'));
    if (last) this.onChange(last.id);
  }

  /** 内容没变就不重画；重画后把焦点放回同一个按钮。 */
  put(selector, html) {
    const el = $(selector);
    if (!el || el.shownHtml === html) return;
    const key = el.contains(document.activeElement) && document.activeElement.dataset.key;
    const top = el.querySelector('.ask-body')?.scrollTop;
    el.shownHtml = html;
    el.innerHTML = html;
    if (top) el.querySelector('.ask-body')?.scrollTo(0, top);
    if (key) el.querySelector(`[data-key="${CSS.escape(key)}"]:not(:disabled)`)?.focus({ preventScroll: true });
  }

  tick() {
    if ($('#tasks')) tickTasks($('#tasks'));
    const el = $('#now .sec-n');
    if (el && !this.resuming && this.data.activity?.since) el.textContent = seconds((Date.now() - this.data.activity.since) / 1000);
  }

  setSession(session) {
    const proofChanged = Boolean(this.session.firstPrompt) !== Boolean(session.firstPrompt);
    this.session = session;
    if (proofChanged && session.provisional && (this.shown === 'loading' || (this.shown === 'error' && UNPROVEN.has(this.data.error?.code)))) this.data.restart();
    if (this.composer) this.composer.key = this.draftKey; // 临时编号换成正式编号后继续用同一份草稿
    if (this.shown === 'ready') {
      this.renderLive();
      if (this.data.failure?.code === 'history_identity_pending' && Boolean(this.conflictTarget()) !== Boolean($('#dockNote [data-do=conflict-terminal]'))) this.showFailure(this.data.failure);
    }
  }

  /* ---------- 动作 ---------- */
  find() {
    if (!this.list) return;
    this.finder ||= new Finder(this, () => { this.finder = null; if (!this.closed) this.composer?.focus(); });
    this.finder.focus();
  }

  conflictTarget() {
    const id = this.data.failure?.terminalSessionId;
    const row = store.session(id);
    return row?.live && row.provisional && row.source === store.session(this.session.id)?.source && store.live.includes(id) ? id : null;
  }

  /** keep：终端里的框一开一关会重画提示，说明原因的那句要留到用户关掉或再发消息。 */
  /** calm：不是出错，只是说一声。 */
  note(text, terminal = false, keep = false, calm = false) {
    this.kept = keep ? [text, terminal, true, calm] : null;
    const action = terminal === 'again' ? '<button class="link" data-do="ctl-again">重试</button>' : terminal === 'conflict' ? '<button class="link" data-do="conflict-terminal">打开终端</button>' : terminal ? '<button class="link" data-do="view" data-id="term">打开终端</button>' : '';
    this.put('#dockNote', text ? plainHtml(text, action, calm) : '');
  }

  deliveryChanged(restored = false) {
    if (!this.composer || this.closed) return;
    const { failure } = this.data;
    if (restored) this.reloadDraft();
    this.renderLive();
    if (failure) this.showFailure(failure);
  }

  showFailure(failure) {
    const html = failureHtml(failure, { can: this.can });
    if (html) { this.put('#dockNote', html); return; }
    if (failure.residue) { this.note(`${explain(failure, 'send')}终端输入框里还留着${failure.code === 'attachment_failed' ? '这张图' : '刚才放进去的内容'}，删掉后再发。`, true); return; }
    const conflict = failure.code === 'history_identity_pending' && this.conflictTarget();
    this.note(`${explain(failure, 'send', store.session(this.session.id)?.source)}${failure.alone === false ? ' 内容接在输入框原有内容的后面。' : ''}`, conflict ? 'conflict' : false);
  }

  /** 现在按了发送也发不出去的原因。 */
  heldWhy() {
    const { data } = this;
    if (data.sending) return '上一条还在发送，稍等再发。';
    if (!data.binding) return '正在核对会话，好了再发。';
    return this.session.state === 'running' ? '它正在处理上一件事，等它做完再发。' : '';
  }

  /** 按了发送却发不出去：说一声为什么，原因过去了自动收起。内容一直在输入框里，不替用户补发。 */
  sayHeld(adding) {
    if (this.data.live.choosing) { this.askChoice(); return; }
    if ($('#historyStatus').textContent) return; // 上面已经写着原因
    const why = adding ? '附件还在添加，好了再发。' : this.heldWhy();
    if (!why) return;
    this.note(`${why}内容留在输入框里。`, false, false, true);
    this.held = adding ? '' : why;
  }

  get can() { return (name) => this.data.live.can(name); }

  /** 只能在终端里用的命令：说清原因，由用户决定去不去，到了终端也由用户自己输入。 */
  async offerTerminal({ name, note }) {
    const { id } = this.session;
    const yes = await ask({ title: `到终端里用 ${name}？`, text: `${note ? `${note.replace(/[。.]$/, '')}。` : ''}牧云不会替你输入，切过去以后请自己写。`, action: '去终端' });
    if (this.closed || this.session.id !== id) return;
    if (yes) this.onTerminal(); else this.composer.focus();
  }

  /** 补全和加号菜单能用什么。 */
  scopeOf() {
    const { live } = this.data;
    return {
      projectId: this.session.projectId, sessionId: this.session.id, source: store.session(this.session.id)?.source,
      files: Boolean(store.capabilities.completeFiles), slash: live.can('slash'),
      attach: Boolean(store.capabilities.attachments && live.can('attach')),
    };
  }

  /** 这个会话里发过的话，从新到旧，连着重复的只留一条。 */
  sent() {
    const texts = this.data.messages.filter((m) => m.role === 'user').map((m) => m.blocks.filter((b) => b.type === 'plain').map((b) => b.text).join('\n')).filter(Boolean).reverse();
    return texts.filter((t, i) => t !== texts[i - 1]);
  }

  send(text, files, draft, how) {
    this.note('');
    if (this.data.editing) return this.sendEdit(text, files, draft);
    if (!how.delivery || how.delivery === 'now') this.list.toEnd();
    return this.data.submit(text, files, draft, !this.session.live, how);
  }

  async stop() {
    const { data } = this;
    if (data.stopping) return;
    data.stopping = true;
    this.composer?.setStopping(true);
    try {
      if (!data.binding) {
        const ready = await data.bound();
        if (ready === null) { data.stopping = false; return; }
        if (!ready) throw null;
        if (!['running', 'waiting'].includes(this.session.state)) { data.stopping = false; if (!this.closed) this.composer?.setStopping(false); return; } // 已经自己停了
      }
      const { status, reason } = await call('session.stop', { sessionId: data.id, binding: data.binding });
      if (status === 'uncertain') this.note('不确定有没有停下来，请到终端看一下', true);
      else if (reason === 'text_returned') this.note('已停止。它还没开始回答，刚发的话退回了终端输入框', true, false, true);
    } catch { this.note('没能停止，请到终端处理', true); }
    data.stopping = false;
    data.listener?.onLive(); // 可能已经离开又回来，由正开着的那一页放开
  }

  /** 排队列表里的按钮。 */
  queueAct(name, id) { this.queueBar.act(name, id); }

  /** 换模型、强度、模式。结果分三种：换好了、确定没换成、不确定；没有明说的都算不确定。危险的模式由入口先确认过。终端里只是提醒要重读对话的，后台已经替用户确认，这里换成以后说一声；牵涉花钱、登录这类的留在终端，由用户自己选。 */
  async setControl(kind, id, confirm) {
    const { live } = this.data;
    try {
      const reply = await live.set(kind, id, confirm);
      if (!reply || this.closed) return;
      if (reply.status === 'applied') {
        const name = labelOf(kind, live.controls?.[kind]?.options.find((o) => o.id === id) || currentOf(live.controls, kind)) || '';
        if (reply.reason === 'rereads_history') { this.note(`已换到 ${name}。下次回复会重读之前的对话，可能慢一些、多用一些额度。`, false, true, true); return; }
        if (this.kept?.[3] || ['again', true].includes(this.kept?.[1])) this.note(''); // 上次换的说明用不着了
        if ($('#dockSay')) $('#dockSay').textContent = `${KIND[kind]}已换成 ${name}`;
      } else if (reply.status === 'unchanged' && reply.reason === 'needs_choice') {
        live.choosing = { id, until: Date.now() + CHOICE };
        this.askChoice();
        this.renderLive();
        setTimeout(() => live.changed(), CHOICE + 20);
      } else if (reply.status === 'unchanged') {
        const again = reply.reason === 'retry';
        this.unset = again ? { kind, id, binding: this.data.binding } : null;
        this.note(`没有换成，还是原来的${KIND[kind]}。${again ? '' : '终端里还有没清掉的内容，请先到终端处理。'}`, again ? 'again' : true, true);
      } else this.unsureSet(kind, reply.reason);
    } catch (err) {
      if (this.closed) return;
      if (err.code === 'option_gone') { this.optionGone(kind); return; }
      if (['timeout', 'internal'].includes(err.code)) { this.unsureSet(kind); return; } // 断线和超时说明不了没有换成
      const text = explain(err, 'controls');
      // 带 reason 的已经退回原样，不用再去终端。
      this.note(text, !err.reason && ['terminal_draft', 'composer_unrecognized', 'blocked'].includes(err.code), Boolean(err.reason));
    }
  }

  /** 终端里的确认框要用户自己选：只带他过去，不转述内容，也不代选。 */
  askChoice() {
    this.unset = null;
    this.note('');
    this.put('#dockNote', noticeHtml({ title: '换模型前需要你自己选一下', actions: [{ run: 'view', id: 'term', label: '去选', primary: true }] }));
  }

  /** 选的那一项已经没有了：没有切换，也不换成别的，顺便把列表更新。 */
  optionGone(kind) {
    this.note(`这个${KIND[kind]}现在选不了，没有切换。`);
    if (store.capabilities.controlsRefresh) this.data.live.refresh(true);
  }

  /** 选项没读到时能给什么办法。 */
  get controlsHelp() { return { retry: Boolean(store.capabilities.controlsRefresh), term: Boolean(this.session.live) }; }
  retryControls() { return this.data.live.refresh(); }

  unsureSet(kind, reason) {
    this.note(reason ? '终端里还开着一个确认框，没能退回。请到终端处理好，再继续发消息。' : `不确定${KIND[kind]}有没有换成，请到终端看一下`, true, true);
  }

  /** 用户点了“重试”：返回上次没换成的那一项，由入口照常走一遍，该确认的还要确认。 */
  takeUnset() {
    const { unset } = this;
    this.unset = null;
    this.note(unset && unset.binding !== this.data.binding ? explain({ code: 'binding_stale' }, 'controls') : '');
    return unset?.binding === this.data.binding ? unset : null;
  }

  async compact() {
    try {
      const { status } = await call('session.compact', { sessionId: this.data.id, binding: this.data.binding });
      this.note(status === 'uncertain' ? '不确定有没有开始压缩，请到终端看一下' : '', status === 'uncertain');
    } catch (err) { this.note(explain(err, 'controls'), true); }
  }

  /* ---------- 确认框 ---------- */
  onAnswerText(box) {
    this.data.live.typed = box.value;
    box.style.height = 'auto';
    box.style.height = `${Math.min(box.scrollHeight + 2, 140)}px`;
    $('#askSend').disabled = !box.value.trim() && !this.data.live.picked.size;
  }
  /** 会放宽权限的先问一次；问的时候确认框变了就不算。 */
  async respond(ids, text) {
    const { live } = this.data;
    const { prompt } = live;
    const chosen = (prompt?.options || []).filter((o) => ids.includes(o.id));
    if (!prompt || !live.answerable || chosen.length !== ids.length || chosen.some((o) => barred(prompt, o))) return;
    const risky = chosen.filter((o) => o.risky);
    if (risky.length) {
      const yes = await ask({ title: '确定这样选？', text: '选了以后，它做同类的事可能不再问你。具体范围以下面这句为准：', list: risky.map((o) => o.label), action: '确定', danger: true });
      if (!yes || this.closed) return;
      if (live.prompt?.id !== prompt.id) { this.note(explain({ code: 'prompt_changed' }, 'prompt')); return; }
    }
    await live.answer({ ...(ids.length ? { optionIds: ids } : {}), text, confirm: risky.length > 0 });
  }
  answer(id) {
    const { prompt, typed } = this.data.live;
    return this.respond([id], prompt && ownerOf(prompt)?.id === id ? typed.trim() : '');
  }
  answerCancel() { return this.data.live.answer({ cancel: true }); }
  answerPick(id) { const { picked } = this.data.live; if (picked.has(id)) picked.delete(id); else picked.add(id); this.renderPrompt(); }
  answerSend() {
    const { picked, typed, prompt } = this.data.live;
    const text = typed.trim();
    const ids = new Set(picked);
    // 文字挂在某一项上的，连那一项一起选。
    if (text && prompt && ownerOf(prompt)) ids.add(ownerOf(prompt).id);
    return this.respond([...ids], text);
  }
  answerMore() { this.data.live.whole = !this.data.live.whole; this.renderPrompt(); }

  restore(id) {
    const alone = this.data.resolve(id, true);
    if (alone === null) return;
    this.data.failure = null;
    this.reloadDraft();
    this.composer.focus();
    this.note(alone ? '已放回输入框。终端里要是已经有这条，就不用再发了。' : '已接在输入框原有内容的后面。终端里要是已经有这条，就不用再发了。');
  }

  forget(id) { if (this.data.resolve(id, false)) this.composer.focus(); }

  /** 草稿后面接上了退回来的内容：光标留在原来的地方。 */
  reloadDraft() {
    const { input } = this.composer;
    const { value, selectionStart, selectionEnd } = input;
    this.composer.reload();
    if (value && input.value.startsWith(value)) input.setSelectionRange(selectionStart, selectionEnd);
  }

  /** 正在组字时等它上屏。 */
  async typed() { while (!this.closed && this.composer?.composing) await new Promise((ok) => { setTimeout(ok, 50); }); }

  toEnd() { this.list?.toEnd(); }
  retry() {
    if (this.data.failure) { this.data.failure = null; this.note(''); }
    this.data.retry();
  }
  older() { this.data.pageError = null; this.data.older(); }

  toggleDiff(button) {
    toggleDiff(button, this.data.open);
    this.list.touched(button.closest('.msg').dataset.id);
  }

  toggleTasks() { this.data.tasksOpen = !this.data.tasksOpen; this.onLive(); }

  /** 历史图片点开看原图；完整输出的查看、继续、收起。 */
  showOriginal(el) { zoomOriginal(el.original.name, () => this.originals.open(el.original)); }
  showOutput(act, el) { this.outputs.act(act, el.closest('.out-bar')); }

  onToggle(details) {
    if (!details.open) this.outputs?.pause(details);
    const { full, open: key } = details.dataset;
    if (full === undefined) this.data.open[details.open ? 'add' : 'delete'](key);
    else this.data.open[details.open ? 'delete' : 'add'](`!${key}`);
    const row = details.closest('.msg');
    if (row) this.list?.touched(row.dataset.id);
  }

}
