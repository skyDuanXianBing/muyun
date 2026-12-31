// 一个会话此刻的状态：能调什么、排队的消息、等待回答的确认、后台任务。只管数据，不碰 DOM。
// 消息记录在 transcript.js；这里的内容都以宿主最近一次给的为准。
import { call } from '../bridge/index.js';
import { store } from '../store.js';
import { said, same } from './user-message.js';

const KINDS = ['model', 'effort', 'mode'];
/** 后台核对时这次没读到的，接着用以前读到的。 */
export const keepRead = (next, old) => ({ ...next, ...Object.fromEntries(KINDS.filter((k) => next[k]?.state === 'error' && old?.[k] && !old[k].state && !old[k].lost).map((k) => [k, old[k]])) });
const DOING = { edit: '正在保存', move: '正在移动' };
/** 毫秒。重新打开会话后队列里少了几条，等这么久还没在对话里看到，才说没有发出。 */
export const SETTLE = { ms: 3000 };

export class Live {
  /** owner 是 Transcript：提供会话编号、binding 和变化通知。 */
  constructor(owner) {
    this.owner = owner;
    this.controls = null;
    this.choosing = null;     // 换模型时终端弹出要用户自己选的确认框：{id: 想换成的, until: 最早什么时候能当它不在了}
    this.sets = 0;            // 换过几次选项
    this.queue = [];
    this.tasks = [];
    this.locals = [];         // 已经点了发送、宿主的队列里还没出现的
    this.left = [];           // 刚离开宿主队列、还没在对话里认出来的
    this.lost = [];           // 没有发出、队列里也没有了的
    this.editing = null;      // 正在改的那条：{id, text, was, saving}
    this.resuming = false;
    this.drafts = new Map();  // clientId → 原来的草稿，撤回时连附件一起放回
    this.setPrompt(null);
  }

  /** whole：这次读到的记录和以前读到的接得上，中间没有漏掉的。 */
  open({ controls, queue, prompt, tasks }, whole) {
    this.take(controls);
    this.tasks = tasks || [];
    const had = [...this.queue, ...this.locals.filter((q) => q.state === 'queued')].filter((q) => q.clientId && !q.removing);
    for (const q of had) if (!this.queue.includes(q)) this.left.push(q);
    this.locals = this.locals.filter((q) => q.state === 'sending');
    this.setQueue(queue || []);
    this.missing = whole ? had : [];
    if (queue) this.settle();
    this.setPrompt(prompt || null);
  }

  patch({ controls, queue, prompt, tasks }) {
    if (tasks !== undefined) this.tasks = tasks || [];
    if (controls !== undefined) this.take(controls);
    if (queue !== undefined) { this.setQueue(queue || []); this.settle(); }
    if (prompt !== undefined) this.setPrompt(prompt);
  }

  /** 运行中的会话里，本来有的项目忽然没给，多半是终端开着别的框读不到。位置留着，不显示旧值。 */
  take(next) {
    const old = this.controls;
    const lost = !old || !this.owner.session?.live ? [] : KINDS.filter((k) => old[k] && !next?.[k]);
    this.controls = lost.length ? { can: {}, ...next, ...Object.fromEntries(lost.map((k) => [k, { options: [], settable: false, lost: true }])) } : next || null;
  }

  /** 重新读选项。quiet：打开菜单时顺便核对，不显示“正在读取”，没读到就照旧。 */
  async refresh(quiet = false) {
    const { binding } = this.owner;
    if (!binding || (!quiet && this.retrying)) return;
    const before = this.controls;
    const { sets } = this;
    this.retrying ||= !quiet;
    if (!quiet) this.controls = { ...before, ...Object.fromEntries(KINDS.filter((k) => before?.[k]?.state === 'error').map((k) => [k, { ...before[k], state: 'loading' }])) };
    const shown = this.controls;
    if (!quiet) this.changed();
    // 同时来的几次只问一次宿主。
    if (this.checking?.binding !== binding) {
      const job = call('controls.refresh', this.target).then((r) => r.controls, () => null);
      const mine = this.checking = { binding, job };
      job.then(() => { if (this.checking === mine) this.checking = null; });
    }
    const next = await this.checking.job;
    if (!quiet) this.retrying = false;
    if (binding !== this.owner.binding) return;
    // 等的时候换过模型，这份里“现在用的”可能还是旧的，不用它。
    if (next && sets === this.sets && !this.setting) this.take(quiet ? keepRead(next, this.controls) : next);
    else if (!quiet && this.controls === shown) this.controls = before;
    this.changed();
  }

  can(name) { return Boolean(this.controls?.can?.[name]); }

  get target() { return { sessionId: this.owner.id, binding: this.owner.binding }; }
  changed() { this.owner.listener?.onLive(); }

  /* ---------- 排队 ---------- */
  setQueue(queue) {
    const stay = new Set(queue.map((q) => q.id));
    const known = new Set(queue.map((q) => q.clientId).filter(Boolean));
    this.left = [...this.left, ...this.queue.filter((q) => q.clientId && !q.removing && !stay.has(q.id))].filter((q) => !known.has(q.clientId)).slice(-8);
    this.queue = queue;
    this.locals = this.locals.filter((q) => q.state === 'sending' && !known.has(q.clientId));
  }

  /** 重新打开后少掉的几条：既不在队列里，也没进入对话，才算没有发出。 */
  settle() {
    clearTimeout(this.timer);
    if (!this.missing?.length) return;
    this.timer = setTimeout(() => {
      const gone = this.missing.filter((q) => this.left.some((x) => x.clientId === q.clientId));
      this.missing = [];
      if (!gone.length) return;
      this.left = this.left.filter((q) => !gone.some((x) => x.clientId === q.clientId));
      this.lost = [...this.lost, ...gone];
      this.changed();
    }, SETTLE.ms);
  }

  draftFor(q) {
    const draft = this.drafts.get(q.clientId);
    return { ...(draft?.text.trim() === q.text ? draft : {}), text: q.text, files: draft?.files || [] };
  }

  /** 不再提示；给了 clientId 就只去掉那一条并返回草稿。 */
  forget(clientId) {
    const own = this.lost.find((q) => q.clientId === clientId);
    this.lost = clientId ? this.lost.filter((q) => q !== own) : [];
    this.changed();
    return own && this.draftFor(own);
  }

  /** 排队的都已放回草稿，不用再找它们去了哪里。 */
  handedBack() {
    clearTimeout(this.timer);
    Object.assign(this, { queue: [], left: [], missing: [], editing: null });
    this.changed();
  }

  /** 改内容、换位置：宿主答应了才改这边的。 */
  async change(id, what, params) {
    const entry = this.queue.find((q) => q.id === id);
    if (!entry || entry.doing) return;
    entry.doing = DOING[what];
    this.changed();
    try {
      await call(`queue.${what}`, { ...this.target, queueId: id, ...params });
      const now = this.queue.find((q) => q.id === id);
      if (now && what === 'edit') now.text = params.text;
      if (now && what === 'move') { this.queue = this.queue.filter((q) => q !== now); this.queue.splice(params.index, 0, now); }
    } finally {
      entry.doing = '';
      this.changed();
    }
  }

  async resume(id) {
    if (this.resuming) return;
    this.resuming = true;
    this.changed();
    try {
      await call('queue.resume', { ...this.target, queueId: id });
      for (const q of this.queue) { q.pausedReason = undefined; q.resumable = false; }
    } finally {
      this.resuming = false;
      this.changed();
    }
  }

  get waiting() { return [...this.queue, ...this.locals]; }

  addLocal(entry, draft) {
    this.locals.push({ id: `local-${entry.clientId}`, removable: false, ...entry, state: 'sending' });
    this.drafts.set(entry.clientId, draft);
  }

  settleLocal(clientId, delivery) {
    const own = this.locals.find((q) => q.clientId === clientId);
    if (own) Object.assign(own, { state: 'queued', delivery });
  }

  /** 这条已经进入对话，或者没有发成。 */
  drop(clientId) { for (const k of ['locals', 'left', 'lost']) this[k] = this[k].filter((q) => q.clientId !== clientId); }

  /** 来源不记录编号时，按先后、图片数和完整文字认出排队的那条。 */
  claim(message) {
    const it = said(message);
    const own = [...this.left, ...this.lost, ...this.locals.filter((q) => q.state === 'queued')].find((q) => same(it, { images: q.attachments || 0, text: q.text }));
    if (own) this.drop(own.clientId);
    return own?.clientId;
  }

  /** 排队的那条带的图片，进入对话后接着用。 */
  shots(clientId) { return this.drafts.get(clientId)?.files.map((f) => ({ name: f.name, url: f.preview })); }

  /** 撤回成功返回原来的草稿。 */
  async unqueue(id) {
    const entry = this.queue.find((q) => q.id === id);
    if (!entry || entry.doing) return null;
    entry.removing = true;
    entry.doing = '正在撤回';
    this.changed();
    try {
      await call('queue.remove', { ...this.target, queueId: id, expectedText: entry.text });
      this.queue = this.queue.filter((q) => q.id !== id);
      return this.draftFor(entry);
    } finally {
      entry.removing = false;
      entry.doing = '';
      this.changed();
    }
  }

  /* ---------- 模型、强度、模式 ---------- */
  async set(kind, id, confirm) {
    if (this.setting) return null;
    this.setting = kind;
    this.sets++;
    this.changed();
    try {
      if (!this.owner.binding) {
        const ready = await this.owner.bound();
        if (ready === null) return null;
        if (!ready) throw { say: '会话还没核对好，没有切换。请稍后再试。' };
        // 等的时候换上了最新的选项。
        if (this.controls?.[kind]?.current === id) return { status: 'applied' };
        if (!this.controls?.[kind]?.options.some((o) => o.id === id)) throw { code: 'option_gone' };
      }
      const { binding } = this.owner;
      const reply = await call('controls.set', { ...this.target, [kind]: id, ...(confirm ? { confirm: true } : {}) });
      if (reply.controls && binding === this.owner.binding) this.take(reply.controls);
      return reply;
    } finally {
      this.setting = null;
      this.changed();
    }
  }

  /* ---------- 确认 ---------- */
  setPrompt(prompt) {
    if (prompt && prompt.id === this.prompt?.id) { this.prompt = prompt; return; }
    this.prompt = prompt;
    this.answering = '';   // '' | sending | sent | uncertain | failed
    this.answerError = null;
    this.cancelled = false;
    this.picked = new Set();
    this.typed = '';
    this.whole = false;    // 全文有没有展开
  }

  /** 这个窗口现在能不能替用户选；只能看的窗口也会收到确认框。 */
  get answerable() { return Boolean(this.can('answer') && (this.owner.canSubmit ?? store.capabilities.submit)); }

  /** 回答一次。不确定有没有按到就锁住，等新的确认框，绝不重复按。 */
  async answer({ optionIds, text, confirm, cancel }) {
    const { prompt } = this;
    if (!prompt || !this.answerable || ['sending', 'sent', 'uncertain'].includes(this.answering)) return;
    this.answering = 'sending';
    this.cancelled = Boolean(cancel);
    this.changed();
    let state = 'failed', error = null;
    try {
      const reply = await call('prompt.answer', { ...this.target, promptId: prompt.id, ...(optionIds ? { optionIds } : {}), ...(text ? { text } : {}), ...(confirm ? { confirm: true } : {}), ...(cancel ? { cancel: true } : {}) });
      state = reply.status === 'uncertain' ? 'uncertain' : 'sent';
    } catch (err) {
      error = err;
      if (err.code === 'timeout') state = 'uncertain'; // 没等到结果，可能已经按下去了
    }
    if (this.prompt?.id !== prompt.id) return;
    this.answering = state;
    this.answerError = error;
    this.changed();
    if (error?.code === 'prompt_changed' || error?.code === 'binding_stale') this.owner.restart();
  }
}
