// 一个会话的记录：分页、实时补丁、断线重读。只管数据，不碰 DOM。
import { call, on, send } from '../bridge/index.js';

import { keepUnsure, settleDraft } from './draft-store.js';
import { giveBack } from './drafts.js';
import { Live } from './live.js';
import { said, same, shotsOf, tidy, useShots } from './user-message.js';
import { store as app } from '../store.js';

// WK custom origins may lack randomUUID, but do expose getRandomValues.
export const clickId = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), (x) => x.toString(16).padStart(2, '0')).join('');

const PAGE = 60;
const QUEUE_MAX = 8; // 后台每个会话最多排这么多
const KEEP = 6;
/** 毫秒。seen：多久没在对话里看到就提醒；reply：宿主一直不回话时最多等多久。都不自动重发。turn：刚发出去，最多等多久它才开始。bind：刚切回来就点了按钮，最多等会话核对多久。prove：临时行多久没对上正式记录就说明原因。 */
export const WAIT = { seen: 30000, reply: 90000, turn: 10000, bind: 8000, prove: 10000 };
const store = new Map();
const reopening = new Set();
// 刚结束时，运行索引先删、历史索引后补。重开时顺序相反。只在这段交接中重试读取。
const TEMPORARY = new Set(['not_found', 'unavailable', 'binding_stale', 'history_stale', 'history_unavailable', 'container_unavailable']);
/** 临时行还没有正式记录时，宿主只会回这两种。 */
export const UNPROVEN = new Set(['first_message', 'record_unmatched']);
const MAYBE = new Set(['duplicate_request', 'internal', 'timeout']); // 这几种说不准有没有发出去，其余的错误都是明确没发
const TRAIL = 8;
const LOOK = 10; // 核对时最多往前翻几页
const SKEW = 2000; // 毫秒。来源记的时间可能比点发送略早
/** 本地的、说不准有没有发出去的。 */
export const unsure = (m) => Boolean(m.local && (m.state === 'uncertain' || m.state === 'unseen'));
const blocksOf = (text, files) => [...files.map((a, i) => ({ id: `a${i}`, type: 'image', name: a.name, url: a.preview })), ...(text ? [{ id: 'p', type: 'plain', text }] : [])];

export class Transcript {
  constructor(sessionId) {
    this.id = sessionId;
    this.messages = [];
    this.byId = new Map();
    this.status = 'idle'; // idle | loading | ready | error
    this.open = new Set();
    this.anchor = null;
    this.listener = null;
    this.live = new Live(this);
  }

  static restoring(id) { return reopening.has(id) || Boolean(store.get(id)?.resuming); }

  static of(sessionId) {
    let t = store.get(sessionId);
    if (t) store.delete(sessionId); else t = new Transcript(sessionId);
    store.set(sessionId, t);
    for (const [id, old] of store) {
      if (store.size <= KEEP) break;
      if (!old.listener && !old.sending && !old.starting && !old.live.waiting.length && !old.live.lost.length && !old.messages.some(unsure)) store.delete(id);
    }
    return t;
  }

  /** The first prompt went to the CLI once, at launch. Do not send it again. A forked session has no such prompt. */
  static launching(id, text, files = [], provisional = true) {
    const t = Transcript.of(id);
    t.starting = provisional;
    if (provisional) t.awaitProof(); else t.proven();
    t.firstRead = Boolean(text || files.length);
    t.status = 'ready';
    t.error = null;
    t.messages = !text && !files.length ? [] : [{ id: 'initial', role: 'user', state: 'sent', blocks: blocksOf(text, files) }];
    t.index();
  }

  /** 会话结束了，排队的文字已经放回草稿：不再当成“没有发出”又提示一遍。 */
  static ended(id) {
    const t = store.get(id);
    if (!t) return;
    t.session = null; // 缓存的还写着“运行中”，不能再拿它去更新左栏
    t.readUntil = Date.now() + WAIT.bind;
    t.live.handedBack();
  }

  /** 终端已经启动不等于记录已经绑定。保留对话和输入稿，旧绑定立即作废。 */
  static holdReopen(id) {
    reopening.add(id);
    const t = store.get(id);
    if (t?.listener) t.restart();
    return () => {
      reopening.delete(id);
      const current = store.get(id);
      if (current) current.readUntil = Date.now() + WAIT.bind;
    };
  }

  get reopening() { return reopening.has(this.id); }

  /** 只有编号还是临时的、又没有证据说明它是空会话时，才需要等。 */
  get unverified() { const row = app.session(this.id); return Boolean(row?.provisional && !row.firstPrompt && !this.terminalDraft); }

  /** 从牧云新建的，等它换成正式编号。到点还没换就说明原因，不一直转；之后真换了照样恢复。 */
  awaitProof() {
    this.proven();
    this.proofTimer = setTimeout(() => { this.unproven = Boolean(this.starting); this.listener?.onState(); }, WAIT.prove);
  }

  proven() { clearTimeout(this.proofTimer); this.unproven = false; this.proveUntil = 0; }

  /** 用户点了重试。临时行重新等正式绑定，不拿别的记录顶替，也不重发任何内容。 */
  retry() {
    this.proven();
    if (!this.starting) return this.restart();
    this.awaitProof();
    call('session.open', { sessionId: this.id, limit: 1 }).catch(() => {}); // 只请后台重新核对，结果以改名通知为准
    return this.listener?.onState();
  }

  async readPage(ticket) {
    let delay = 150;
    for (;;) {
      try {
        const page = await call('session.open', { sessionId: this.id, limit: PAGE });
        // 记录刚落盘时可能只有文件头。不能拿空页抹掉已交给终端的首句。
        if (this.firstRead && page.session?.id === this.id && !page.messages.some((m) => m.role === 'user')) throw { code: 'not_found' };
        return page;
      } catch (err) {
        if (UNPROVEN.has(err.code) && this.unverified && Date.now() < this.proveUntil) {
          await new Promise((resolve) => setTimeout(resolve, this.proveUntil - Date.now()));
          if (this.ticket !== ticket || !this.listener) return;
          continue;
        }
        if (!TEMPORARY.has(err.code) || !this.readUntil || Date.now() >= this.readUntil) throw err;
        const left = this.readUntil - Date.now();
        await new Promise((resolve) => setTimeout(resolve, Math.min(delay, left)));
        if (this.ticket !== ticket || !this.listener) return;
        if (Date.now() >= this.readUntil) throw err;
        delay = Math.min(delay * 2, 1000);
      }
    }
  }

  /** 正在显示的话整段重读：会话结束或重新打开以后，原来的 binding 就不作数了。 */
  static async reread(id) {
    const t = store.get(id);
    if (!t?.listener) return;
    t.session = null;
    await t.restart();
  }

  /** 开始显示：读最近一页，并让宿主持续推送这个会话的变化。 */
  async start(listener) {
    this.listener = listener;
    if (this.starting) { listener.onState(); return; }
    if (this.status === 'loading') return;
    this.suggestion = null;
    this.binding = null;
    const ticket = this.ticket = Symbol('read');
    if (this.firstRead) {
      this.error = null;
      this.readUntil ||= Date.now() + WAIT.bind;
    }
    this.historyRead = !this.firstRead && !this.reopening && app.session(this.id)?.live === false;
    if (this.historyRead) {
      this.session = null;
      this.error = null;
      this.slow = false;
    }
    if (this.status !== 'ready' || this.historyRead) this.status = 'loading';
    if (this.status === 'loading' || this.firstRead) listener.onState();
    if (this.reopening) return;
    if (this.unverified) this.proveUntil ||= Date.now() + WAIT.prove;
    let slow, timeout;
    try {
      const read = this.readPage(ticket);
      if (this.historyRead) slow = setTimeout(() => {
        if (ticket === this.ticket && this.listener) { this.slow = true; this.listener.onState(); }
      }, 3000);
      const page = this.historyRead ? await Promise.race([read, new Promise((_, reject) => {
        timeout = setTimeout(() => reject({ code: 'open_timeout' }), WAIT.bind);
      })]) : await read;
      if (this.ticket !== ticket || !this.listener) return;
      if (page.session.id !== this.id) throw { code: 'binding_stale' };
      if (this.historyRead && !page.binding) throw { code: 'binding_stale' };
      this.resumeOnly = Boolean(page.resumeOnly);
      this.readUntil = 0;
      this.firstRead = false;
      this.rereading = false;
      Object.assign(this, { canSubmit: page.canSubmit, binding: page.binding, seq: page.seq, before: page.before || null, session: page.session, activity: page.activity || null, suggestion: page.suggestion || null });
      const tail = this.messages.findLast((m) => !m.local && m.id !== 'initial')?.id;
      this.live.open(page, !tail || page.messages.some((m) => m.id === tail));
      page.messages.forEach((m) => this.receive(m));
      this.matchEchoes(page.messages);
      // 离开的这段时间里，排队的可能已经进入对话。
      if (this.live.left.length || this.live.lost.length) for (const m of page.messages) if (m.role === 'user' && !m.clientId && !this.byId.has(m.id)) m.clientId = this.live.claim(m);
      const arrived = new Set(page.messages.map((m) => m.clientId).filter(Boolean));
      if (!this.resumeOnly) this.listener?.onReplace(() => this.arrange(page.messages, this.messages.filter((m) => m.local && !m.merged && !arrived.has(m.clientId))));
      this.status = 'ready';
      this.error = null;
    } catch (err) {
      if (this.ticket !== ticket) return;
      this.rereading = false;
      // 首句已交给终端。读失败只能重读，不能将消息退回或诱导再次发送。
      this.status = this.firstRead ? 'ready' : 'error';
      this.readUntil = 0;
      this.error = err;
      this.binding = null;
      this.ticket = null; // a late reply cannot publish this view or release a pending send
    } finally {
      clearTimeout(timeout);
      clearTimeout(slow);
    }
    this.listener?.onState();
  }

  /** 刚切回来时会话还在核对，点了按钮就等它好了再做。true 可以做，false 等不到，null 用户已经离开。 */
  async bound() {
    const { listener } = this;
    const until = Date.now() + WAIT.bind;
    while (!this.binding) {
      if (!listener || this.listener !== listener) return null;
      if (this.status === 'error' || Date.now() > until) return false;
      await new Promise((ok) => { setTimeout(ok, 30); });
    }
    return true;
  }

  /** 停止显示。宿主可以不再跟踪；已读的内容留着，回来时先显示再更新。 */
  stop() {
    this.terminalDraft = false;
    this.rereading = false;
    this.readUntil = 0;
    this.listener = null;
    this.ticket = null;
    this.suggestion = null;
    this.binding = null;
    if (this.status === 'loading') this.status = 'idle';
    send('session.close', { sessionId: this.id });
  }

  /** 本地的按发送时的位置排进记录里，后来的消息在它下面。发送时的最后一条找不到了，就看再前面的几条。 */
  arrange(rows, local) {
    const place = new Map(rows.map((m, i) => [m.id, i]));
    const after = new Map();
    for (const m of local) {
      const at = m.trail.map((id) => place.get(id)).find((i) => i !== undefined) ?? -1;
      after.set(at, [...(after.get(at) || []), m]);
    }
    this.messages.splice(0, this.messages.length, ...(after.get(-1) || []), ...rows.flatMap((m, i) => [m, ...(after.get(i) || [])]));
    this.index();
  }

  /** 它后面已经有真实的消息了。 */
  passed(message) { return this.messages.findLastIndex((m) => !m.local) > this.messages.indexOf(message); }

  /** 说不准的那条，用户自己决定：移除，或者连图片一起放回输入框。返回输入框里是不是只有它；没有这条时返回 null。 */
  resolve(id, back) {
    const m = this.byId.get(id);
    if (!m || !unsure(m)) return null;
    const { draft } = m;
    m.resolved = true; // 迟到的结果不再把它找回来
    if (this.listener) this.listener.onReplace(() => this.drop(id)); else this.drop(id);
    if (back) return giveBack(this.id, draft);
    if (!this.messages.some(unsure)) settleDraft(this.id);
    return true;
  }

  /**
   * 重开以后核对：上次说不准的那条，对话里有没有。返回 true 有，false 没有，null 核对不了，undefined 页面已经换走。
   * 先从发送时最后一条的编号往后找；编号没有或对不上（记录被重写过）就只认时间，都要正文和图片数一样。
   */
  async findSent({ text, at, images = 0, after }) {
    const { listener } = this;
    const want = said({ blocks: blocksOf(text.trim(), Array.from({ length: images }, () => ({}))) });
    for (let turn = 0; turn <= LOOK; turn++) {
      while (this.listener === listener && (this.status === 'loading' || this.status === 'idle' || this.paging)) await new Promise((ok) => { setTimeout(ok, 30); });
      if (!listener || this.listener !== listener) return undefined;
      if (this.status === 'error' || this.pageError) return null;
      const rows = this.messages.filter((m) => !m.local);
      const from = after ? rows.findIndex((m) => m.id === after) : -1;
      const twins = (list) => list.filter((m) => m.role === 'user' && same(said(m), want));
      if (from >= 0) return twins(rows.slice(from + 1)).length > 0;
      const past = rows.find((m) => m.ts)?.ts < at - SKEW; // 已经翻过发送那一刻，编号还没出现，说明记录被重写过
      if (!this.before || past) {
        const list = twins(rows);
        if (list.some((m) => m.ts >= at - SKEW)) return true;
        return list.some((m) => !m.ts) ? null : false; // 没有时间的同文说明不了是哪一次发的，不当成已经发出
      }
      await this.older();
    }
    return null;
  }

  index() {
    this.byId.clear();
    for (const m of this.messages) this.byId.set(m.id, m);
  }

  async older() {
    if (!this.binding || !this.before || this.paging) return;
    this.paging = true;
    this.pageError = null;
    this.listener?.onPaging();
    const { ticket } = this;
    try {
      const page = await call('session.read', { sessionId: this.id, binding: this.binding, before: this.before, limit: PAGE });
      if (this.ticket !== ticket) return;
      const fresh = page.messages.filter((m) => !this.byId.has(m.id));
      fresh.forEach((m) => this.receive(m));
      this.before = page.before || null;
      this.listener?.onReplace(() => {
        const rows = [...fresh, ...this.messages.filter((m) => !m.local)];
        const local = this.messages.filter((m) => m.local);
        // 翻到了发送时的位置，才知道它后面有没有同一条。
        if (local.some((m) => unsure(m) && fresh.some((r) => r.id === m.after || m.trail?.includes(r.id)))) this.matchEchoes(rows);
        this.arrange(rows, local.filter((m) => !m.merged));
      });
    } catch (err) {
      if (this.ticket !== ticket) return;
      if (err.code === 'binding_stale') { this.restart(); return; }
      this.pageError = err;
    } finally {
      this.paging = false;
      this.listener?.onPaging();
    }
  }

  restart() {
    const { listener } = this;
    this.status = 'idle';
    this.paging = false;
    this.rereading = Boolean(listener); // 同一个会话重读：能接着打字，读完才能发
    return listener && this.start(listener);
  }

  /** 宿主推来的补丁。序号不连续说明漏了，整段重读。 */
  patch({ binding, seq, ops, activity, suggestion, session, ...rest }) {
    if (binding !== this.binding || this.status !== 'ready') return;
    if (seq <= this.seq) return;
    if (seq !== this.seq + 1) { this.restart(); return; }
    this.seq = seq;
    if (session) this.session = session;
    if (activity !== undefined) this.activity = activity;
    if (ops?.some((op) => op.op === 'upsert' && op.message.role === 'user' && !this.byId.has(op.message.id))) this.suggestion = null;
    if (suggestion !== undefined) this.suggestion = suggestion;
    this.live.patch(rest);
    for (const op of ops || []) this.apply(op);
    this.listener?.onState();
  }

  apply(op) {
    const { listener } = this;
    if (op.op === 'text') {
      const block = this.byId.get(op.messageId)?.blocks.find((b) => b.id === op.blockId);
      if (!block) return;
      block.md += op.append;
      listener?.onChange(op.messageId);
    } else if (op.op === 'remove') {
      if (this.byId.has(op.messageId)) listener?.onReplace(() => this.drop(op.messageId));
    } else if (op.op === 'upsert') {
      const { message } = op;
      this.receive(message);
      if (message.role === 'user' && !op.before && !this.byId.has(message.id)) this.matchEchoes([message], true);
      if (message.role === 'user' && !this.byId.has(message.id)) {
        if (message.clientId) this.live.drop(message.clientId); else message.clientId = this.live.claim(message);
        if (!message.shots) useShots(message, this.live.shots(message.clientId));
      }
      const pending = message.clientId && this.messages.find((m) => m.local && m.clientId === message.clientId);
      if (pending?.state === 'uncertain') settleDraft(this.id);
      const old = this.byId.get(message.id);
      if (old) {
        Object.assign(old, message);
        listener?.onChange(message.id);
      } else {
        listener?.onReplace(() => {
          if (pending) this.drop(pending.id);
          for (const m of this.messages.filter((x) => x.merged)) this.drop(m.id);
          const at = op.before ? this.messages.findIndex((m) => m.id === op.before) : -1;
          if (at >= 0) this.messages.splice(at, 0, message); else this.messages.push(message);
          this.byId.set(message.id, message);
        });
      }
      // 答得太快，没赶上看到“运行中”：这一轮的回答已经写完，或者被中断，也算结束。
      const over = message.role === 'assistant' ? message.state === 'done' : message.blocks.some((b) => b.type === 'interrupted');
      if (this.turn && over && this.messages.findLastIndex((m) => m.role === 'user') < this.messages.findIndex((m) => m.id === message.id)) this.turnSeen();
    }
  }

  drop(id) {
    const at = this.messages.findIndex((m) => m.id === id);
    if (at >= 0) this.messages.splice(at, 1);
    this.byId.delete(id);
  }

  /** 收到一条正式记录：去掉给 agent 看的路径；以前认出过的，编号和缩略图接着用。 */
  receive(message) {
    if (message.role !== 'user') return;
    tidy(message, app.source(this.session?.source)?.attachmentNote);
    const old = this.byId.get(message.id);
    if (old) { message.clientId ||= old.clientId; useShots(message, old.shots); }
  }

  /** 发送时最后一条已知记录现在排第几，它后面才可能是这一句。回退会删掉那一条，就看再前面的；都不在了，读到了整份记录才按时间认。定不了返回 undefined。 */
  tailOf(m, rows) {
    if (!m.after) return -1;
    for (const id of m.trail || [m.after]) { const at = rows.findIndex((r) => r.id === id); if (at >= 0) return at; }
    const since = m.draft?.sent?.at;
    if (this.before || !since) return undefined;
    const at = rows.findIndex((r) => r.ts >= since - SKEW);
    return at < 0 ? undefined : at - 1;
  }

  // 来源的记录不带点击编号，只能按发送的先后认：图片数和原文都一样才算，一条正式记录只认一条。
  // 只看发送时最后一条已知记录之后的内容，更早的同文消息不算。
  // 说不准有没有发出去的一直留意着：用户可能在终端里自己发了，之后见到同一条就合并，不再提示。
  matchEchoes(rows, append = false) {
    const initial = this.byId.get('initial');
    const first = initial && rows.find((r) => r.role === 'user');
    if (first && same(said(first), said(initial))) useShots(first, shotsOf(initial));
    const waiting = this.messages.filter((m) => m.local && !m.merged && (!m.checked || unsure(m)))
      .map((m) => ({ m, said: said(m), tail: append ? -1 : this.tailOf(m, rows) }))
      .filter((w) => w.tail !== undefined);
    let from = 0;
    rows.forEach((row, at) => {
      if (row.role !== 'user') return;
      const it = said(row);
      const known = Boolean(row.clientId);
      let k = waiting.findIndex((w, i) => at > w.tail && !w.m.merged && !w.m.checked && !unsure(w.m) && (known ? row.clientId === w.m.clientId : i >= from && same(it, w.said)));
      const twins = waiting.filter((w) => unsure(w.m) && !w.m.merged && at > w.tail && (known && row.clientId === w.m.clientId || same(it, w.said)));
      if (k < 0 && !twins.length) return;
      if (k >= 0) {
        // 后发的都到了，前面没认出来的不会再到。
        for (let i = from; i < k; i++) waiting[i].m.checked = true;
        from = Math.max(from, k + 1);
      } else k = waiting.indexOf(twins[0]);
      const { m } = waiting[k];
      m.checked = true;
      m.echoId = row.id;
      row.clientId ||= m.clientId;
      useShots(row, shotsOf(m));
      for (const w of twins) w.m.merged = true;
      if (m.commandPending && m.state === 'uncertain') row.commandPending = true;
      if (twins.length && !this.messages.some((x) => unsure(x) && !x.merged)) settleDraft(this.id);
    });
  }

  /** 刚写进去、还没看到它开始的这一小段：状态仍是上一轮的，再发就该排队。 */
  expectTurn() {
    clearTimeout(this.turnTimer);
    this.turn = true;
    this.turnTimer = setTimeout(() => { this.turnSeen(); this.listener?.onState(); }, WAIT.turn);
  }

  /** 已经开始了，之后以真实状态为准。 */
  turnSeen() { clearTimeout(this.turnTimer); this.turn = false; }

  /** 现在发的话前面还有没做完的。 */
  get behind() { return Boolean(this.turn) || this.live.waiting.some((q) => q.delivery !== 'steer'); }

  /** how：{delivery?, clearDraft?, command?}。排队和插话的消息先放在排队列表里，进入对话后才算一条消息。 */
  async submit(text, attachments, draft, resuming, { delivery, clearDraft, command } = {}) {
    if (this.sending || !this.binding) { const alone = giveBack(this.id, draft); if (!this.sending) this.failure = { code: 'not_ready', alone }; this.listener?.deliveryChanged(true); return; }
    let clientId = clickId();
    const { suggestion } = this;
    const message = {
      id: `local-${clientId}`, clientId, local: true, role: 'user', state: 'sending',
      after: this.messages.findLast((m) => !m.local)?.id,
      trail: this.messages.filter((m) => !m.local).slice(-TRAIL).map((m) => m.id).reverse(),
      draft,
      blocks: blocksOf(text, attachments),
    };
    draft.sent = { at: Date.now(), images: attachments.length, after: message.after };
    let later = delivery === 'queue' || delivery === 'steer';
    const show = () => {
      if (this.byId.has(message.id)) return;
      const add = () => { this.messages.push(message); this.byId.set(message.id, message); };
      if (this.listener) this.listener.onReplace(add); else add();
    };
    const hide = () => {
      if (this.listener) this.listener.onReplace(() => this.drop(message.id)); else this.drop(message.id);
    };
    this.sending = true;
    this.resuming = resuming;
    this.failure = null;
    if (later) this.live.addLocal({ clientId, text, attachments: attachments.length, delivery }, draft); else show();
    this.listener?.deliveryChanged();
    let restored = false, timer;
    const check = () => {
      if (message.state !== 'sending' || !this.messages.includes(message)) return;
      if (this.resuming) { setTimeout(check, WAIT.seen); return; }
      message.state = 'unseen';
      this.listener?.onChange(message.id);
    };
    setTimeout(check, WAIT.seen);
    const late = new Promise((_, no) => { timer = setTimeout(() => no({ code: 'internal' }), WAIT.reply); });
    const post = () => Promise.race([late, call('session.send', {
      sessionId: this.id, binding: this.binding, clientId, text, attachments: attachments.map((a) => a.id),
      ...(delivery ? { delivery } : {}), ...(clearDraft ? { clearDraft: true } : {}), ...(command ? { command: command.id } : {}),
    })]);
    // 它其实已经在忙，而且明确没有写入：改成排队，只试一次。旧编号用过了，再用会被当成重复，所以连本地这条一起换新的。
    const queueInstead = (err) => {
      if (err.code !== 'agent_working' || later || !this.live.can('queue') || attachments.length || clearDraft || command) throw err;
      clientId = message.clientId = clickId();
      delivery = 'queue';
      later = true;
      hide();
      this.live.addLocal({ clientId, text, attachments: 0, delivery }, draft);
      this.listener?.deliveryChanged();
      return post();
    };
    try {
      const { status, delivery: actual } = await post().catch(queueInstead);
      if (command && status === 'uncertain') message.commandPending = true;
      message.state = status === 'written' ? 'sent' : status !== 'queued' ? 'uncertain' : message.state === 'unseen' ? 'unseen' : 'sending';
      const waits = status === 'queued' && (actual || (later && delivery));
      if (waits === 'queue' || waits === 'steer') {
        if (!later) { hide(); this.live.addLocal({ clientId, text, attachments: attachments.length, delivery: waits }, draft); }
        if (!this.live.queue.some((q) => q.clientId === clientId)) this.live.settleLocal(clientId, waits); else this.live.drop(clientId);
      } else if (later) {
        this.live.drop(clientId);
        if (!this.messages.some((m) => m.clientId === clientId)) show();
      }
      if (message.state === 'uncertain') draft.unsure = draft.sent;
      if (message.state === 'uncertain' && !message.echoId) keepUnsure(this.id); else settleDraft(this.id);
      if (status === 'written' && !['running', 'waiting'].includes(this.session?.state)) this.expectTurn();
      if (this.suggestion?.id === suggestion?.id) this.suggestion = null;
    } catch (err) {
      this.live.drop(clientId);
      if (MAYBE.has(err.code)) {
        message.state = 'uncertain';
        draft.unsure = draft.sent;
        if (!message.echoId && !message.resolved) show();
        if (message.echoId) settleDraft(this.id); else keepUnsure(this.id);
      } else {
        this.failure = err;
        err.queueFull = err.code === 'conflict' && this.live.queue.length >= QUEUE_MAX;
        err.withImages = attachments.length > 0; // 按本次点击判断，不能读用户后来改过的草稿
        if (!message.resolved) {
          await this.listener?.typed(); // 正在组字的话等它上屏，免得把拼音打断
          err.alone = giveBack(this.id, draft);
          restored = true;
          hide();
        }
      }
    } finally {
      clearTimeout(timer);
      this.resuming = this.sending = false;
      const echo = this.byId.get(message.echoId);
      if (echo && message.commandPending) echo.commandPending = true; // 命令进了对话，结果还没看到
      this.listener?.onChange(echo?.id || message.id);
      this.listener?.deliveryChanged(restored);
    }
  }
}

on('session.patch', (patch) => { const t = store.get(patch.sessionId); if (t?.listener) t.patch(patch); });
/** 临时编号换成正式编号：同一份记录换个名字，已显示的内容和位置都留着。 */
export function renameTranscript(from, to) {
  const t = store.get(from);
  if (!t) return;
  store.delete(from);
  // A late rename for an inactive placeholder must not evict the open
  // transcript (or its in-flight send) at the now canonical ID.
  if (!t.listener && store.has(to)) return;
  t.id = to;
  t.terminalDraft = false;
  t.starting = false;
  t.proven();
  store.set(to, t);
  if (t.listener) t.restart();
}

on('session.reset', ({ sessionId }) => { const t = store.get(sessionId); if (t?.listener) t.restart(); else if (t && !t.sending && !t.messages.some(unsure)) store.delete(sessionId); });
