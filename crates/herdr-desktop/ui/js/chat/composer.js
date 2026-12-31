// 输入框：写字、附件、补全、发送方式。发送的结果由外面处理。
import { $, esc, icon, statusIcon } from '../lib/dom.js';
import { call, send } from '../bridge/index.js';
import { ask } from '../dialog.js';
import { item, menuOpen, openMenu, refreshMenu } from '../menu.js';
import { store } from '../store.js';
import { admit, tooMany } from './attachments.js';
import { Completer } from './complete.js';
import { canPick, leftHtml, openAll, openPicker, rightHtml } from './controls.js';
import { draftChanged, draftOf, takeDraft, writeDraft } from './drafts.js';
import { picture } from './pictures.js';
import { sendKeys, wantsSend } from './send-key.js';

const MAX_HEIGHT = 220;
const PADDING = 18; // 与样式里 textarea 的上下内边距一致

const DELIVERY = {
  queue: { label: '排队', note: '等这一轮结束后再处理', icon: 'clock', say: '继续写，会排到这一轮结束后' },
  steer: { label: '立即插话', note: '现在就告诉它，手上的事接着做', icon: 'steer', say: '继续写，会现在就告诉它' },
};

export function composerHtml({ placeholder }) {
  return `<div class="composer" id="composer"><div class="complete" id="complete" hidden></div><div class="thumbs" id="thumbs" hidden></div>
    <div class="write"><textarea id="input" rows="1" placeholder="${esc(placeholder)}" aria-label="消息" aria-describedby="ghostSay" aria-autocomplete="list" aria-controls="complete" aria-expanded="false"></textarea><div class="ghost" id="ghost" aria-hidden="true" hidden><span class="text"></span><span class="key">Tab 接受</span></div></div><span class="sr" id="ghostSay" aria-live="polite"></span>
    <div class="tools-row"><button class="icon-btn" data-do="plus" id="plus" data-key="plus" aria-haspopup="menu" aria-label="添加" title="添加" hidden>${icon('plus')}</button><span class="ctls" id="ctlLeft"></span><span class="ctls end" id="ctlRight"></span>
    <button class="send stop" data-do="stop" id="stop" aria-label="停止" title="停止（⌘.）" hidden>${icon('stop')}</button>
    <span class="send-group" id="sendGroup"><button class="send" data-do="send" id="send" aria-label="发送" title="发送">${icon('up')}</button><button class="send-how" data-do="send-how" id="sendHow" data-key="send-how" aria-haspopup="menu" aria-label="发送方式" title="发送方式" hidden>${icon('chev', 'chev')}</button></span></div></div>`;
}

/** 从列表里选的命令还在不在：后面只能是结尾或空白，改成别的字就不算了。 */
function commandOf({ text, command }) {
  const key = command?.insert.trim(), whole = text.trim();
  return key && whole.startsWith(key) && !/^\S/.test(whole.slice(key.length)) ? command : undefined;
}

export class Composer {
  /**
   * onSend(text, files, draft, {delivery, command, clearDraft}) 由外部提供；onHeld(附件还没添加好) 说明为什么现在按了也发不出去；onError 显示附件失败；
   * onTerminal(command) 处理只能在终端里用的命令；onNew() 处理要另开会话的命令；context() 给补全用；history() 返回以前发过的文字，从新到旧。
   */
  constructor(key, { onSend, onHeld, onError, onTerminal, onNew, help = () => ({}), onPicker = () => {}, context = () => ({}), history = () => [] }) {
    Object.assign(this, { key, onSend, onHeld, onError, onTerminal, onNew, help, onPicker, context, history, past: null, live: {} });
    this.input = $('#input');
    this.box = $('#composer');
    this.input.value = this.draft.text;
    this.completer = new Completer(this.input, $('#complete'), { context, onPick: (command) => { if (command) this.draft.command = { id: command.id, name: command.name, insert: command.insert, confirm: command.confirm }; this.typed(); this.completer.update(); }, onElsewhere: (command) => this.elsewhere(command) });
    this.input.addEventListener('input', () => { this.past = null; this.typed(); if (!this.composing) this.completer.update(); });
    this.input.addEventListener('compositionstart', () => { this.composing = true; });
    this.input.addEventListener('compositionend', () => { this.composing = false; this.completer.update(); });
    this.input.addEventListener('click', () => this.completer.update());
    this.input.addEventListener('blur', () => this.completer.close());
    this.placeholder = this.input.placeholder;
    this.input.addEventListener('keydown', (e) => this.onKey(e));
    this.input.addEventListener('paste', (e) => {
      const files = [...e.clipboardData.files];
      if (files.length) { e.preventDefault(); this.add(files); }
    });
    this.watchDrop();
    this.renderFiles();
    this.fit();
    this.renderTools();
  }

  get draft() { return draftOf(this.key); }

  focus() { this.input.focus(); }

  typed() { writeDraft(this.key, this.input.value); this.fit(); this.sync(); }

  write(text) {
    this.input.value = text;
    this.input.setSelectionRange(text.length, text.length);
    this.typed();
  }

  onKey(e) {
    if (this.completer.onKey(e)) return;
    // 中文输入法组字时的按键归输入法，尤其是用来上屏的回车。
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Tab') { this.onTab(e); return; }
    if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey && this.recall(e.key === 'ArrowUp' ? 1 : -1)) { e.preventDefault(); return; }
    const want = wantsSend(e);
    if (!want) return;
    e.preventDefault();
    this.submit(want === 'other' && this.others ? { delivery: this.others } : {});
  }

  /** ↑ 取回以前发过的话：只在输入框空着，或正在翻看时有效，不会盖掉写了一半的内容。 */
  recall(step) {
    if (this.past === null && (step < 0 || this.input.value)) return false;
    const list = this.history();
    const at = (this.past ?? -1) + step;
    if (at >= list.length) return this.past !== null;
    this.past = at < 0 ? null : at;
    this.write(at < 0 ? '' : list[at]);
    return true;
  }

  /* ---------- 底部的控制项和发送方式 ---------- */
  /** live：{state, behind, stop, queue, steer, controls, setting, agent, model, placeholder}。behind：看着空闲，其实前面还有没做完的。 */
  setLive(live) {
    this.live = live;
    this.setBusy();
    this.basePlaceholder = live.placeholder;
    this.renderTools();
    this.sync();
    refreshMenu();
    // 可选项比打字晚到：已经写了 / 就把列表补上。
    const { slash } = this.context();
    if (slash !== this.slash) { this.slash = slash; if (!this.composing && document.activeElement === this.input) this.completer.update(); }
  }

  setBusy() { this.busy = !this.live.hold && (Boolean(this.stopping) || this.live.state === 'running' || this.live.state === 'waiting'); }

  /** 运行中能用的发送方式。命令不能插话。 */
  get ways() { return ['queue', 'steer'].filter((k) => this.live[k] && !(k === 'steer' && commandOf(this.draft))); }

  /** 现在按回车会怎么发；空闲时没有这个值。 */
  get delivery() {
    if (this.live.state !== 'running') return this.live.behind && !this.busy && this.live.queue ? 'queue' : undefined;
    const can = this.ways;
    return can.includes(store.prefs.busyDelivery) ? store.prefs.busyDelivery : can[0];
  }
  /** ccN 答完了、只剩后台命令在跑时也报“运行中”。附件排不了队，前面又没有等着的，就直接发；后台核实它真在回答会退回来。 */
  get direct() { return this.live.state === 'running' && this.draft.files.length > 0 && !this.live.behind && /^cc[1-9][0-9]*$/.test(this.live.agent || ''); }
  /** 两种都支持时的另一种，多按一个键。 */
  get others() { return this.live.state === 'running' && this.ways.length > 1 ? (this.delivery === 'queue' ? 'steer' : 'queue') : undefined; }

  openHow(anchor) {
    openMenu(anchor, ['queue', 'steer'].map((k) => item({ run: 'set-how', id: k, lead: icon(DELIVERY[k].icon), label: DELIVERY[k].label, note: DELIVERY[k].note, checked: k === this.delivery, keys: sendKeys()[k === this.delivery ? 'send' : 'other'] })).join(''), { up: true, align: 'end', label: '发送方式' });
  }
  setHow(id) { store.setPref({ busyDelivery: id }); this.refresh(); this.focus(); }
  /** 偏好变了：发送方式和按键提示跟着变。 */
  refresh() { this.renderTools(); this.sync(); }

  put(el, html) {
    if (el.shownHtml === html) return;
    const key = el.contains(document.activeElement) && document.activeElement.dataset.key;
    el.shownHtml = html;
    el.innerHTML = html;
    if (key) ($(`[data-key="${key}"]:not(:disabled)`, el) || this.input).focus({ preventScroll: true });
  }

  renderTools() {
    const { controls, setting } = this.live;
    this.put($('#ctlLeft'), leftHtml(controls, setting));
    this.put($('#ctlRight'), rightHtml(controls, setting, { agent: this.live.agent || '', model: this.live.model }));
    $('#plus').hidden = !this.adds.length;
  }

  get adds() {
    const { files, slash, attach } = this.context();
    return [
      attach && { run: 'attach', lead: icon('clip'), label: '图片或文件', note: '也可以直接粘贴、拖进来', keys: '⌘U' },
      files && { run: 'insert', id: '@', lead: icon('at'), label: '引用项目里的文件', keys: '@' },
      slash && { run: 'insert', id: '/', lead: icon('slash'), label: '命令和技能', keys: '/', disabled: Boolean(this.input.value) },
    ].filter(Boolean);
  }
  openPlus(anchor) { openMenu(anchor, this.adds.map(item).join(''), { up: true, label: '添加' }); }

  /** 打开选项菜单，不给 kind 就是合在一起的那个。先用手上的列表，同时让外面去核对。 */
  openControls(anchor, kind) {
    const get = () => this.live.controls;
    if (kind) openPicker(anchor, get, kind, this.help()); else openAll(anchor, get, this.help());
    // 菜单里是“没读到”时，由用户点重试。
    if (menuOpen() && (!kind || kind === 'model') && !get().model?.state) this.onPicker();
  }

  /** 牧云里有对应选择的直接打开；现在换不了的，和其他要到终端里用的一样处理。 */
  elsewhere(command) {
    this.typed();
    if (command.opens === 'new' && this.onNew) { this.onNew(); return; }
    if (canPick(this.live.controls, command.opens)) {
      if (this.live.setting) { this.onError({ say: '上一次切换还没完成，等一下再换。' }); return; }
      // 窄窗口里单独的按钮是藏着的，用合在一起的那个定位。等这次点击过去再打开，免得被当成点了菜单外面。
      setTimeout(() => {
        const anchor = [`[data-key="ctl-${command.opens}"]`, '[data-key="ctl-all"]'].map((s) => $(s, this.box)).find((n) => n?.checkVisibility());
        if (anchor) this.openControls(anchor, command.opens);
      });
      return;
    }
    this.onTerminal?.(command);
  }

  /** 从加号菜单插入 @ 或 /，接着弹出补全。 */
  insert(sign) {
    const { input } = this;
    const at = sign === '/' ? 0 : input.selectionStart;
    const gap = at && !/\s/.test(input.value[at - 1]) ? ' ' : '';
    input.setRangeText(gap + sign, at, input.selectionEnd, 'end');
    input.focus();
    this.typed();
    this.completer.closed = null;
    this.completer.update();
  }

  fit() {
    const { input } = this;
    input.style.height = 'auto';
    const ghost = $('#ghost');
    const h = ghost.hidden ? input.scrollHeight - PADDING : ghost.offsetHeight;
    input.style.height = `${Math.min(h, MAX_HEIGHT)}px`;
    input.style.overflowY = h > MAX_HEIGHT ? 'auto' : 'hidden';
  }

  /* ---------- 下一句预测 ---------- */
  setSuggestion(suggestion) {
    if (suggestion?.id === this.suggestion?.id && suggestion?.text === this.suggestion?.text) return;
    this.suggestion = suggestion || null;
    this.sync();
  }

  get offering() { return !this.readOnly && Boolean(this.suggestion?.text) && !this.input.value && !this.busy && !this.sending; }

  renderSuggestion() {
    const ghost = $('#ghost');
    const on = this.offering;
    this.input.placeholder = on ? '' : this.placeholder;
    if (ghost.hidden === !on && (!on || ghost.firstChild.textContent === this.suggestion.text)) return;
    ghost.hidden = !on;
    ghost.firstChild.textContent = on ? this.suggestion.text : '';
    $('#ghostSay').textContent = on ? `预测的下一句：${this.suggestion.text}。按 Tab 接受` : '';
    this.fit();
  }

  /** 只在显示着预测时接管 Tab；其他时候照常移动焦点。 */
  onTab(e) {
    if (!this.offering || e.shiftKey || e.metaKey || e.ctrlKey || e.altKey) return;
    e.preventDefault();
    this.write(this.suggestion.text);
  }

  sync() {
    const { text, files } = this.draft;
    const full = Boolean(text.trim()) || files.length > 0;
    const { direct } = this;
    const how = direct ? undefined : this.delivery;
    this.placeholder = this.readOnly || (this.stopping ? '正在停止，停下后再发' : how ? DELIVERY[how].say : this.basePlaceholder) || '';
    this.renderSuggestion();
    const button = $('#send'), group = $('#sendGroup'), stop = $('#stop');
    const had = [button, stop].includes(document.activeElement);
    // 运行中：不支持排队就只有“停止”；支持时，写了内容才出现发送键。
    group.hidden = !this.live.history && (Boolean(this.readOnly) || (this.busy && !((how || direct) && full)));
    stop.hidden = !this.busy || !this.live.stop;
    $('#sendHow').hidden = direct || !this.others;
    group.classList.toggle('how', Boolean(how));
    const label = how ? DELIVERY[how].label : '发送';
    this.put(button, how ? `${icon(DELIVERY[how].icon)}<span>${label}</span>` : icon('up'));
    button.setAttribute('aria-label', label);
    button.title = `${label}（${sendKeys().send}）`;
    button.disabled = Boolean(this.readOnly) || Boolean(this.live.hold) || Boolean(this.stopping) || Boolean(this.sending) || !full || files.some((f) => !f.id);
    if (had && !document.activeElement?.checkVisibility()) this.input.focus();
  }

  /** 停下来有了结果才放开：看着空闲时后台可能还在核对，这时发会被拒。写的字一直留着。 */
  setStopping(on) {
    this.stopping = on;
    const stop = $('#stop');
    stop.disabled = on;
    this.put(stop, on ? statusIcon('running') : icon('stop'));
    stop.setAttribute('aria-label', on ? '正在停止' : '停止');
    this.setBusy();
    this.sync();
  }

  submit({ delivery, clearDraft, agreed } = {}) {
    const button = $('#send');
    if (this.sending || this.readOnly || button.disabled || $('#sendGroup').hidden) {
      const { text, files } = this.draft;
      if (text.trim() || files.length) this.onHeld?.(files.some((f) => !f.id)); // 按了不能没反应
      return;
    }
    const over = tooMany(this.draft.files);
    if (over) { this.onError({ say: over }); return; }
    const later = this.direct ? 'now' : delivery || this.delivery;
    if (this.draft.files.length && (later === 'queue' || later === 'steer')) { this.onError({ say: '带附件的消息不能排队或插话，等它这一轮结束再发。内容留在输入框里。' }); return; }
    const chosen = commandOf(this.draft);
    const whole = this.draft.text.trim();
    if (chosen && /\p{Cc}/u.test(whole)) { this.onError({ say: '命令要写在一行里，去掉换行再发。' }); return; }
    if (chosen?.confirm && agreed !== whole) { this.agree(chosen, whole, { delivery, clearDraft }); return; }
    if (this.defer?.({ delivery, clearDraft, agreed })) return;
    const draft = takeDraft(this.key);
    const text = draft.text.trim();
    const how = later;
    this.past = null;
    this.input.value = '';
    this.completer.close();
    this.renderFiles();
    this.fit();
    this.onSend(text, draft.files, draft, { ...(how ? { delivery: how } : {}), ...(clearDraft ? { clearDraft } : {}), ...(chosen ? { command: chosen } : {}) });
  }

  /** 来源要求先说清楚的命令：同意只对这一次、这段文字有效。取消时内容还在输入框里。 */
  async agree({ name, insert, confirm }, whole, how) {
    const yes = await ask({ title: `发送 ${name || insert.trim()}？`, text: confirm, action: '发送' });
    if (!this.input.isConnected) return; // 期间已经换到别的会话
    if (yes && this.draft.text.trim() === whole) this.submit({ ...how, agreed: whole });
    else this.focus();
  }

  setReadOnly(notice) {
    if (this.readOnly === notice) return;
    this.readOnly = notice;
    this.input.disabled = Boolean(notice);
    this.input.setAttribute('aria-label', notice || '消息');
    this.sync();
  }

  setSending(on) {
    this.sending = on;
    $('#send').setAttribute('aria-busy', String(Boolean(on)));
    this.sync();
  }

  /** 换成另一份草稿，比如修改以前的消息时。 */
  use(key) { this.key = key; this.past = null; this.completer.close(); this.reload(); }

  /** 草稿在外面变过，重新显示。 */
  reload() {
    this.input.value = this.draft.text;
    this.renderFiles();
    this.fit();
  }

  /* ---------- 附件 ---------- */
  /** 拖到聊天区任何地方都算，不必对准输入框。 */
  watchDrop() {
    const area = this.box.closest('.body');
    if (area.dropFor) { area.dropFor = this; return; } // 新会话页会重画输入框，监听只装一次
    area.dropFor = this;
    const leave = () => area.classList.remove('drop');
    area.addEventListener('dragover', (e) => {
      if (![...e.dataTransfer.types].includes('Files')) return;
      e.preventDefault();
      if (area.dropFor.context().attach) area.classList.add('drop');
    });
    area.addEventListener('dragleave', (e) => { if (!area.contains(e.relatedTarget)) leave(); });
    area.addEventListener('drop', (e) => {
      if (![...e.dataTransfer.types].includes('Files')) return;
      e.preventDefault();
      leave();
      const folder = [...e.dataTransfer.items].some((x) => x.webkitGetAsEntry?.()?.isDirectory);
      if (folder) area.dropFor.onError({ code: 'is_dir' }); else area.dropFor.add([...e.dataTransfer.files]);
    });
  }

  async pick() {
    if (!this.context().attach) return;
    const { key } = this;
    try {
      const { files } = await call('attachments.pick');
      const draft = draftOf(key);
      const { ok, say } = admit(draft.files, files);
      const extra = files.filter((f) => !ok.includes(f)).map((f) => f.id);
      if (extra.length) send('attachments.discard', { ids: extra });
      draft.files.push(...ok.map((f) => ({ ...f, preview: f.url })));
      draftChanged(key);
      if (say) this.onError({ say });
      if (key === this.key) { this.renderFiles(); this.focus(); }
    } catch (err) { this.onError(err); }
  }

  async add(files) {
    if (!files.length || this.readOnly) return;
    if (!this.context().attach) { this.onError({ code: 'unsupported' }); return; }
    // 上传期间可能切到别的会话或已经发出，所以认准这一份草稿。
    const { draft, key } = this;
    const changed = () => { if (draftOf(key) === draft) draftChanged(key); };
    const show = () => { if (this.input.isConnected) this.renderFiles(); };
    const { ok, say } = admit(draft.files, files.map((file) => ({ file, name: file.name || '粘贴的图片', type: file.type, size: file.size })));
    if (say) this.onError({ say });
    await Promise.all(ok.map(async ({ file, name }) => {
      const entry = { name, size: file.size, preview: file.type.startsWith('image/') ? URL.createObjectURL(file) : null };
      draft.files.push(entry);
      changed();
      show();
      try {
        const saved = await call('attachments.add', { name, mime: file.type, data: await base64(file) });
        if (draft.files.includes(entry)) Object.assign(entry, saved); else send('attachments.discard', { ids: [saved.id] });
      } catch (err) {
        const at = draft.files.indexOf(entry);
        if (at >= 0) { draft.files.splice(at, 1); changed(); this.onError({ code: err.code, file: name }); }
      }
      show();
    }));
  }

  remove(i) {
    const [gone] = this.draft.files.splice(i, 1);
    draftChanged(this.key);
    if (gone?.id) send('attachments.discard', { ids: [gone.id] });
    this.renderFiles();
    this.focus();
  }

  renderFiles() {
    const { files } = this.draft;
    const box = $('#thumbs');
    box.hidden = !files.length;
    box.innerHTML = files.map((f, i) => `<div class="thumb${f.id ? '' : ' loading'}" title="${esc(f.name)}">${f.preview ? '<i data-pic></i>' : `<span class="fname">${icon('read')}<span class="cut">${esc(f.name)}</span></span>`}${f.id ? '' : `<span class="wait" role="status" aria-label="正在添加 ${esc(f.name)}">${statusIcon('running')}</span>`}<button data-do="unfile" data-id="${i}" aria-label="移除 ${esc(f.name)}" title="移除">${icon('x')}</button></div>`).join('');
    const pictures = files.filter((f) => f.preview);
    box.querySelectorAll('[data-pic]').forEach((slot, i) => {
      const shot = picture(pictures[i].preview, pictures[i].name);
      shot.firstChild.dataset.do = 'zoom';
      slot.replaceWith(shot);
    });
    this.sync();
  }
}

const base64 = (file) => new Promise((done, fail) => {
  const reader = new FileReader();
  reader.onload = () => done(reader.result.slice(reader.result.indexOf(',') + 1));
  reader.onerror = () => fail(reader.error);
  reader.readAsDataURL(file);
});
