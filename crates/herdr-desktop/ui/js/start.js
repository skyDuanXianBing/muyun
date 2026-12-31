// 新会话页：选项目、选 agent、写第一条消息。
import { clickId, Transcript } from './chat/transcript.js';
import { $, chevron, esc, icon, passFocus, putRows, statusIcon } from './lib/dom.js';
import { call, on, send } from './bridge/index.js';
import { when } from './lib/format.js';
import { Composer, composerHtml } from './chat/composer.js';
import { defaultEffort, effortFor, labelOf, optionsOf, waitingControls } from './chat/controls.js';
import { loadDraft, loadSoon, lostNote, settleDoubt, settleDraft } from './chat/draft-store.js';
import { carryDraft, draftOf, newKey, putBack } from './chat/drafts.js';
import { keepRead } from './chat/live.js';
import { explain } from './errors.js';
import { archiveButton } from './sidebar/host.js';
import { store } from './store.js';

const controls = new Map(); // 项目和 agent → 可选项和这次选的值；只在本次运行里记着
const keyOf = (source, projectId) => `${source}\n${projectId}`;
const reading = new Map(); // 正在读的，同一份只问一次
const checking = new Set(); // 已经有列表、正在后台核对的
let pushes = 0; // 宿主推来过几次新列表
const unread = new Set(); // 这次没读到的
const MAYBE = new Set(['start_unknown', 'internal', 'timeout', 'duplicate_request']); // 说不准有没有建好
const GONE = '这个模型现在选不了，请重新选一个。你写的内容还在。';
const partly = (c) => ['model', 'effort', 'mode'].some((k) => c?.[k]?.state === 'error'); // 只读到一部分
const pendingNotices = new Map(); // 没成功时人不在那一页：回来再说
let active, starting = false;
let opened = null; // 最近一次没成功的新建留下的会话编号
const failures = {
  start_failed: '没能启动，你写的内容还在。可以再试一次，或换一个 agent',
  start_unknown: '还不能确认是否已启动，请先到 Herdr 核对，不要重复发送。',
  start_cancelled: '已停止等待，文字和图片还在。已打开的标签不会关闭。',
  duplicate_request: '这个请求已处理，请先核对运行中的会话。',
  too_large: '第一句不能超过 64 KiB，请缩短后再发。',
  command_prompt: '这句话可能被识别成命令或文件参数，请换成普通文字。',
  unsupported_shell: '此登录 shell 暂不支持安全启动，请到 Herdr 终端操作。',
  not_found: '找不到项目目录，请重新选择项目。',
  busy: '正在启动其他会话，请稍后再试。',
  models_unread: '没读到上次选的模型，还没有发送。可以重新读取，或再发一次，用它自己的默认模型。',
  unavailable: '没能新建会话：后台服务没有响应。',
};

/** 没成功、但窗格已经开了的那个会话。只认宿主给的编号，不猜；要在运行列表里才去得了。 */
const openedPane = () => (store.live.includes(opened) ? opened : null);
on('session.renamed', ({ from, session }) => { if (from === opened) opened = session.id; });

/** 换了默认模型以后，之前读到的可选项要重新套用一遍。 */
export function forgetControls() { controls.clear(); reading.clear(); active?.loadControls(); }

/** 上次在这一页选的优先，其次是设置里的默认；只写进这一次新建，不碰 agent 自己的配置。 */
const wanted = (source) => store.prefs.newPicks?.[source] || store.prefs.newDefaults?.[source];

/** 把想要的选项套进刚读到的列表，选项还在才用。 */
function apply(c, want) {
  let next = { ...c, changed: {} };
  for (const kind of ['model', 'effort', 'mode']) {
    if (!want?.[kind] || !next[kind]?.settable || !optionsOf(next, kind).some((o) => o.id === want[kind])) continue;
    next = { ...next, [kind]: { ...next[kind], current: want[kind] }, changed: { ...next.changed, [kind]: want[kind] } };
    if (kind === 'effort') next.picked = true;
    if (kind === 'model') next = followModel(next);
  }
  return next;
}

/** 放好刚读到的列表。等的时候用户可能已经选了几项，选项还在就留着。 */
function keep(key, source, got) {
  const old = controls.get(key);
  const want = { ...wanted(source), ...old?.changed };
  let next = apply(keepRead(got, old), want);
  if (!next.effort?.current) next = followModel(next);
  // 选好的模型没有了：名字留着，不拿默认的顶替，等用户重新选。
  if (want.model && !next.changed.model && next.model?.settable && !next.model.state && next.model.options.length) {
    const label = labelOf('model', old?.model?.options.find((o) => o.id === want.model)) || (old?.gone && old.model.currentLabel) || '上次选的模型';
    Object.assign(next, { gone: true, told: Boolean(old?.gone && old.told), model: { ...next.model, current: want.model, currentLabel: label }, changed: { ...next.changed, model: want.model } });
  }
  controls.set(key, { ...next, confirmed: Boolean(old?.confirmed && next.changed.mode) });
}
/** 先给的是上次读到的列表，后台核对出变化再推一次。 */
on('source.controls', ({ projectId, source, controls: got }) => {
  const key = keyOf(source, projectId);
  if (!got || !(controls.has(key) || unread.has(key))) return;
  unread.delete(key);
  pushes++;
  keep(key, source, got);
  if (active?.key === key && !starting) active.showControls();
});

/** 换了模型，强度跟着变。自己选的才随新建带上、下次还用；默认的不带，由 agent 自己决定。 */
function followModel(c) {
  if (!c.effort || c.effort.state) return c;
  const effort = effortFor(c, Boolean(c.picked));
  if (c.picked && effort === c.effort.current) return c;
  const { effort: _, ...changed } = c.changed;
  return { ...c, picked: false, effort: { ...c.effort, current: effort }, changed };
}

export class StartView {
  constructor(host, { projectId, onCreated }) {
    Object.assign(this, { host, onCreated, projectId });
    const preferred = store.prefs.newSource;
    this.source = /^cc[1-9][0-9]*$/.test(preferred) || store.sources.some((s) => s.id === preferred) ? preferred : store.sources[0]?.id;
    if (!store.history.has(projectId)) store.loadHistory(projectId);
    active = this;
    this.render();
    let installed = store.sources;
    this.off = store.onChange(() => {
      if (installed !== store.sources && !starting) {
        installed = store.sources;
        // Never migrate a pending draft to a different account on removal.
        if (!this.source) this.source = installed.find((s) => s.id === store.prefs.newSource)?.id || installed[0]?.id;
        this.render();
      }
      this.renderRecent();
      if (this.failed && this.pane !== openedPane()) this.noteFailure(this.failed);
    });
  }

  destroy() {
    this.closed = true;
    if (this.imageStart) send('session.cancelCreate', { clientId: this.imageStart });
    if (active === this) active = null;
    this.off();
  }

  render() {
    const p = store.project(this.projectId);
    const notes = $('#recentNotes', this.host); // 换 agent 会重画，还没收起的提示留着
    this.host.innerHTML = `<div class="start"><div class="col"><h2>要做什么？</h2>
      <div class="pick"><div><span class="lb">项目</span><button class="btn" data-do="pick-project" data-key="pick-project" aria-haspopup="menu" aria-label="项目：${esc(p.name)}">${icon('folder')}<span class="cut">${esc(p.name)}</span>${chevron}</button></div>
      <div><span class="lb">agent</span><div class="seg" role="group" aria-label="选择 agent">${store.sources.map((s) => `<button data-do="pick-source" data-id="${esc(s.id)}" data-key="ag-${esc(s.id)}" aria-pressed="${s.id === this.source}">${esc(s.name)}</button>`).join('')}</div></div></div>
      <div style="position:relative"><div id="dockNote"></div>${composerHtml({ placeholder: '说说要做什么' })}</div>
      <div class="recent" id="recent"><div class="recent-head"></div><div id="recentRows"></div><div id="recentNotes" role="status"></div></div></div></div>`;
    if (notes) $('#recentNotes').replaceWith(notes);
    this.renderRecent();
    this.composer = new Composer(this.draftKey, { onSend: (...a) => this.create(...a), onError: (err) => this.note(explain(err, 'attachment')), context: () => this.scopeOf(), help: () => this.controlsHelp, onPicker: () => this.checkControls(), onNew: () => this.note('这里就是新会话，直接写第一句话。'), onTerminal: (command) => this.note(`${command.name} 要在会话的终端里用，这里先写第一句话。`) });
    this.showControls();
    this.loadControls();
    if (starting) this.setLaunching(true);
    if (!store.sources.some((s) => s.id === this.source)) {
      this.composer.setReadOnly('请先选择可用的 agent');
      this.note(store.sources.length ? '原来的 agent 现在不可用，请重新选择。' : '暂未找到可用的 agent。');
    } else if (!store.capabilities.create) {
      this.composer.setReadOnly('暂不支持新建会话，请到终端操作');
      this.note('暂不支持新建会话，请在 Herdr 终端里启动 agent。');
    }
    const notice = pendingNotices.get(this.draftKey);
    if (notice && !starting) { pendingNotices.delete(this.draftKey); this.noteFailure(notice); }
    this.bringBack();
  }

  get draftKey() { return newKey(this.projectId); }

  /** 这个项目上次没发出去的文字放回输入框。 */
  async bringBack() {
    const { composer, draftKey: key } = this;
    await loadDraft(key);
    if (this.closed || this.composer !== composer) return;
    if (composer.input.value !== draftOf(key).text) composer.reload();
    const lost = lostNote(key) || await settleDoubt(key, () => (this.closed ? undefined : null), '最近的会话');
    if (!lost || this.closed || this.composer !== composer) return;
    if (composer.input.value !== draftOf(key).text) composer.reload();
    if (!this.failed) this.note(lost);
  }

  renderRecent() {
    const p = store.project(this.projectId);
    if (!p) return; // 项目刚被关闭，入口马上会换页
    const h = store.history.get(this.projectId);
    const away = this.away ? store.archives.get(this.projectId) || { ids: [], status: 'loading' } : null;
    const list = away || h;
    const ids = away ? away.ids : (h?.ids || []).slice(0, 3);
    const rows = ids.map((id) => store.session(id)).map((s) => `<div class="item-row" data-menu="sess" data-id="${esc(s.id)}"><button class="row" data-do="open" data-id="${esc(s.id)}" data-key="r-${esc(s.id)}" data-name="${esc(s.title)}"><span class="t cut">${esc(s.title)}</span><span>${esc(store.source(s.source).name)}</span><span class="when">${when(s.updatedAt)}</span></button><span class="acts">${archiveButton(s, s.title, 'r', true)}</span></div>`);
    if (!ids.length) rows.push(`<p>${!list || list.status === 'loading' ? '正在读取' : list.status === 'error' ? (away ? '没读到已归档的会话。' : '没读到以前的会话，不影响新建。') : away ? '没有已归档的会话。' : h.archivedTotal ? '没有别的会话了。' : '还没有会话。发出第一条消息后，会话会出现在这里和左侧栏。'}</p>`);
    if (away?.status === 'error') rows.push('<button class="link" data-do="recent-more">重试</button>');
    else if (away?.next) rows.push(`<button class="link" data-do="recent-more">${away.status === 'loading' ? '正在读取' : '展开更多'}</button>`);
    const flip = away ? '返回最近的会话' : h?.archivedTotal ? `已归档（${h.archivedTotal}）` : '';
    const box = $('#recent'), head = $('.recent-head', box);
    const spot = [...$('#recentRows').children].indexOf(document.activeElement?.closest?.('#recentRows > *'));
    const html = `<h3>${esc(p.name)}里${away ? '已归档的会话' : '最近的会话'}</h3>${flip ? `<button class="link" data-do="recent-away" data-key="recent-away">${flip}</button>` : ''}`;
    if (head.shownHtml !== html) {
      const had = head.contains(document.activeElement);
      head.innerHTML = head.shownHtml = html;
      if (had) $('.link', head)?.focus();
    }
    putRows($('#recentRows'), rows);
    // 焦点所在的那一行收走了，交给顶上来的那一行。
    if (spot >= 0 && document.activeElement === document.body) passFocus(($('#recentRows').children[spot] || $('#recentRows').lastElementChild)?.querySelector('button'));
  }

  /** 在“最近的会话”和“已归档”之间换。 */
  flipRecent() {
    this.away = !this.away;
    if (this.away) store.loadArchived(this.projectId);
    this.renderRecent();
  }
  moreArchived() { store.loadArchived(this.projectId, { more: Boolean(store.archives.get(this.projectId)?.next) }); }

  get key() { return keyOf(this.source, this.projectId); }
  get controls() { return controls.get(this.key); }

  scopeOf() {
    const can = this.controls?.can;
    return {
      projectId: this.projectId, source: this.source, files: Boolean(store.capabilities.completeFiles), slash: Boolean(can?.slash),
      attach: Boolean(store.capabilities.attachments && can?.attach),
    };
  }

  /** 读这个 agent 能选什么。没读到要说出来，可以重试；不挡着用户按默认值新建。 */
  async loadControls(refresh = false) {
    const { key, projectId, source } = this;
    if (!store.capabilities.newControls || !store.sources.some((s) => s.id === source)) return;
    if (controls.has(key) && !partly(controls.get(key))) { this.checkControls(); return; }
    if (!reading.has(key)) reading.set(key, call('source.controls', { projectId, source, ...(refresh ? { refresh: true } : {}) }).catch(() => null));
    const job = reading.get(key);
    unread.delete(key);
    this.showControls();
    const got = await job;
    if (reading.get(key) === job) {
      reading.delete(key);
      if (got) keep(key, source, got);
      else if (!controls.has(key)) unread.add(key);
    }
    if (!this.closed && key === this.key) this.showControls();
  }

  /** 打开这一页或模型菜单时核对一次：先用手上的，有变化再换；没读到就照旧，不打扰。 */
  async checkControls(refresh = false) {
    const { key, projectId, source } = this;
    if (!store.capabilities.newControls || !controls.has(key) || reading.has(key) || checking.has(key)) return;
    checking.add(key);
    const seen = pushes;
    const got = await call('source.controls', { projectId, source, ...(refresh ? { refresh: true } : {}) }).catch(() => null);
    checking.delete(key);
    if (!got || !controls.has(key) || seen !== pushes) return; // 等的时候宿主推来了更新的，用那一份
    keep(key, source, got);
    if (!this.closed && key === this.key && !starting) this.showControls();
  }

  get controlsHelp() { return { retry: true, note: '直接发送会用它自己的默认值。' }; }
  retryControls() { return this.loadControls(true); }

  /** 选过模型、列表还没读完就发送：等它读完，免得悄悄用了别的模型。 */
  async settleControls() {
    const job = reading.get(this.key);
    if (!job || !wanted(this.source)) return;
    const got = await job;
    await null; // 让 loadControls 先把结果放好
    if (!got || got.model?.state === 'error') throw Object.assign(new Error('models unread'), { code: 'models_unread' });
  }

  showControls() {
    const source = store.source(this.source);
    let shown = this.controls || (store.capabilities.newControls ? waitingControls(unread.has(this.key) ? 'error' : 'loading') : null);
    if (this.controls && reading.has(this.key)) shown = Object.fromEntries(Object.entries(shown).map(([k, v]) => [k, v?.state === 'error' ? { ...v, state: 'loading' } : v]));
    this.composer.setLive({ controls: shown && { ...shown, usage: undefined, auto: source.name }, agent: source.name, model: source.model, placeholder: '说说要做什么' });
    if (this.controls?.gone && !this.controls.told) { this.controls.told = true; this.note(GONE); }
  }

  setControl(kind, id, confirm) {
    const now = this.controls;
    let next = { ...now, [kind]: { ...now[kind], current: id }, changed: { ...now.changed, [kind]: id } };
    if (kind === 'effort') {
      next.picked = Boolean(id) && id !== defaultEffort(now); // 自己选过的强度，换模型时能用就不动
      if (!next.picked) next = followModel(next); // 选回默认：不带，也不再记着上次选的
    }
    if (kind === 'model') { if (now.gone) this.note(''); next = followModel({ ...next, gone: false }); }
    next.confirmed = kind === 'mode' ? Boolean(confirm) : now.confirmed;
    controls.set(this.key, next);
    // 权限不记：放开确认的选择每次都要自己点。
    const { model, effort } = next.changed;
    if (kind !== 'mode') store.setPref({ newPicks: { ...store.prefs.newPicks, [this.source]: { ...(model ? { model } : {}), ...(effort ? { effort } : {}) } } });
    this.showControls();
    this.composer.focus();
  }

  refresh() { this.composer.refresh(); }

  /** 点“打开终端”要去的那个新窗格。 */
  conflictTarget() { return openedPane(); }

  /** 新建没成功的说明；窗格要是已经开了，旁边给“打开终端”。它可能晚一点才出现在左栏里。 */
  noteFailure(text) {
    this.pane = openedPane();
    this.note(text, this.pane ? '<button class="link" data-do="conflict-terminal">打开终端</button>' : '');
    this.failed = text;
  }

  note(text, action = '') {
    this.failed = null;
    $('#dockNote').innerHTML = text ? `<div class="dock-note" role="alert"><span>${esc(text)}</span>${action}<button class="icon-btn" data-do="note-close" aria-label="关闭提示">${icon('x')}</button></div>` : '';
  }

  async setProject(id) {
    const from = this.draftKey;
    await loadSoon(newKey(id));
    if (this.closed || starting) return;
    carryDraft(from, newKey(id));
    this.projectId = id;
    this.away = false;
    if (!store.history.has(id)) store.loadHistory(id);
    this.render();
    $('[data-key="pick-project"]').focus();
  }

  setSource(id) {
    this.source = id;
    store.setPref({ newSource: id });
    this.render();
    $(`[data-key="ag-${CSS.escape(id)}"]`).focus();
  }

  /** 新建时说选项没有了：什么都没发出。模型就停在“选不了”，不换成别的，顺便更新列表。返回要说的话。 */
  optionGone(command) {
    const { model } = this.controls?.changed || {};
    if (command) { this.checkControls(true); return model ? '选的模型或命令有变动，还没有发送。请重新选一次，你写的内容还在。' : explain({ code: 'option_gone' }, 'send'); }
    if (model) controls.set(this.key, { ...this.controls, gone: true, told: true });
    this.checkControls(true);
    return model ? GONE : '选的那一项已经没有了，还没有发送。请重新选一次，你写的内容还在。';
  }

  setLaunching(on) {
    this.composer.setSending(on);
    this.composer.input.disabled = on;
    for (const button of this.host.querySelectorAll('.pick button')) button.disabled = on;
    $('#dockNote').innerHTML = on ? `<div class="now" role="status">${statusIcon('running')}正在启动</div>` : '';
  }

  // 残留可能只有一部分。只有服务端核实完整图文、宿主复核同一临时终端，
  // 且当前页仍在看原项目时，才把这一次的草稿交给那个终端。
  showTerminalDraft(err) {
    const id = err.terminalSessionId;
    const s = store.session(id);
    if (err.reason !== 'first_draft_verified' || !id || this.closed || active !== this
        || !store.live.includes(id) || !s?.live || !s.provisional
        || s.source !== 'codex' || s.source !== this.source || s.projectId !== this.projectId) return false;
    this.imageStart = null;
    const t = Transcript.of(id);
    t.terminalDraft = true;
    if (this.onCreated(s)) return true;
    t.terminalDraft = false;
    return false;
  }

  async create(_text, files, draft, { command } = {}) {
    const key = this.draftKey;
    if (starting || !store.sources.some((s) => s.id === this.source)) { putBack(key, draft); return; }
    starting = true;
    this.setLaunching(true);
    store.setPref({ newSource: this.source });
    let reply, failure, effortLeft = false;
    const clientId = clickId();
    if (files.length) this.imageStart = clientId;
    const renamed = new Map();
    draft.sent = { at: Date.now(), images: files.length };
    opened = null;
    const off = on('session.renamed', ({ from, session }) => {
      if (session.projectId === this.projectId && session.source === this.source && session.live && !session.provisional) renamed.set(from, session);
      else renamed.delete(from);
    });
    // 新建期间的改名不是永久别名：原临时行重新出现时，先前的映射已经失效。
    const offList = on('agents.changed', ({ agents }) => {
      for (const [from, to] of renamed) {
        if (agents.some((s) => s.id === from) || !agents.some((s) => s.id === to.id && s.live && !s.provisional)) renamed.delete(from);
      }
    });
    try {
      await this.settleControls();
      if (this.controls?.gone) throw { code: 'option_gone' };
      effortLeft = !this.controls?.changed?.effort;
      reply = await call('session.create', {
        projectId: this.projectId, source: this.source, clientId,
        text: draft.text, attachments: files.map((f) => f.id), ...this.controls?.changed, ...(this.controls?.confirmed ? { confirm: true } : {}), ...(command ? { command: command.id } : {}),
      });
    } catch (err) {
      const residue = files.length && err.code === 'attachment_failed' && err.residue === true;
      if (residue && this.showTerminalDraft(err)) {
        settleDraft(key);
        return;
      }
      if (residue || MAYBE.has(err.code)) draft.unsure = draft.sent; // 未核清的残留不能直接重发
      putBack(key, draft);
      const at = err.terminalSessionId;
      opened = renamed.get(at)?.id || at || null;
      if (err.code === 'option_gone') {
        failure = this.optionGone(command);
      } else if (residue) {
        failure = '终端输入框里可能还有刚才的内容。文字和图片已保留，请先到“运行中”核对，再决定是否重发。';
      } else if (files.length && MAYBE.has(err.code)) {
        failure = '还不能确认第一条消息是否发出。文字和图片已保留，请先到终端核对，不要重复发送。';
      } else if (files.length && err.code === 'denied') {
        failure = explain({ code: err.code, withImages: true }, 'send');
      } else if (files.length && ['attachment_expired', 'unsupported_type', 'attachment_failed'].includes(err.code)) {
        failure = explain(err, 'send');
      } else {
        failure = failures[err.code] || (files.length ? '第一条消息未发出，文字和图片已保留。请到终端查看。' : '没能新建会话，文字已保留。');
      }
      if (active?.draftKey !== key) pendingNotices.set(key, failure);
    } finally {
      this.imageStart = null;
      off();
      offList();
      starting = false;
      if (active) {
        active.setLaunching(false);
        active.showControls();
        if (failure && active.draftKey === key) { active.composer.reload(); active.noteFailure(failure); active.composer.focus(); }
      }
    }
    if (!reply) return;
    settleDraft(key);
    const mapped = renamed.get(reply.session.id);
    const session = mapped && store.live.includes(mapped.id) && !store.live.includes(reply.session.id)
      ? store.session(mapped.id) : reply.session;
    if ((reply.starting || !session.provisional) && !this.closed) Transcript.launching(session.id, draft.text, files, Boolean(session.provisional));
    store.update({ ...session, effortLeft }); // 没选强度：聊天里在读到真实档位以前写“默认”
    if (!this.closed) this.onCreated(session);
  }
}
