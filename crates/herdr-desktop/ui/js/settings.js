// 设置弹窗：常规、新会话、通知、已归档、从列表移除。宿主没有的能力，对应的一页就不出现。
import { call, on } from './bridge/index.js';
import { APP_NAME } from './app-name.js';
import { currentOf, labelOf, optionsOf } from './chat/controls.js';
import { sheet } from './dialog.js';
import { explain } from './errors.js';
import { $, esc, statusIcon } from './lib/dom.js';
import { when } from './lib/format.js';
import { store } from './store.js';
import { CHOICES, SIZES, currentSize, currentTheme } from './theme.js';

const can = (name) => Boolean(store.capabilities[name]);
const pref = (key, first, others) => (others.includes(store.prefs[key]) ? store.prefs[key] : first);

/** 常规页的选项：键、名字、说明、可选值、现在的值。 */
const GENERAL = [
  { key: 'theme', name: '外观', options: CHOICES, now: currentTheme },
  { key: 'textSize', name: '字号', note: '聊天、文件和左栏一起变，终端不变', options: SIZES, now: currentSize },
  { key: 'sendKey', name: '发送键', options: [['enter', '回车'], ['mod', '⌘ 回车']], now: () => pref('sendKey', 'enter', ['mod']), note: () => (pref('sendKey', 'enter', ['mod']) === 'mod' ? '回车换行' : '⇧ 回车换行') },
  { key: 'busyDelivery', name: '它正忙时', note: '默认怎么发出去。只支持其中一种的 agent 不受影响', options: [['queue', '排队'], ['steer', '立即插话']], now: () => pref('busyDelivery', 'queue', ['steer']) },
  { key: 'toolDetail', name: '工具过程', options: [['brief', '简略'], ['normal', '标准'], ['full', '详细']], now: () => pref('toolDetail', 'normal', ['brief', 'full']), note: () => ({ brief: '只说用了几步', normal: '说明做了什么，点开看每一步', full: '直接列出每一步' })[pref('toolDetail', 'normal', ['brief', 'full'])] },
];
const NOTIFY = [
  { key: 'done', cap: 'notifications', name: '完成时通知' },
  { key: 'waiting', cap: 'notifications', name: '等你确认时通知' },
  { key: 'title', cap: 'notifications', name: '通知里写出会话标题', note: '不开就只写项目和 agent。消息正文、命令和文件内容从不写进通知' },
  { key: 'badge', cap: 'badge', name: 'Dock 图标上显示数量', note: '未读和等你确认的会话' },
];

const KEPT = {
  archived: { load: (cursor) => store.allArchived(cursor), change: { archived: false }, back: '取消归档', allowed: () => can('sessionMarks'), bad: '没读到已归档的会话', empty: '没有已归档的会话。在左栏的会话上点右键可以归档，归档只是收起来，记录都还在。' },
  hidden: { load: (cursor) => store.allHidden(cursor), change: { hidden: false }, back: '恢复', allowed: () => can('sessionHide'), bad: '没读到从列表移除的会话', lead: `只是${esc(APP_NAME)}不显示它们，会话文件还在原处。恢复后会回到原来的项目里。`, empty: '没有从列表移除的会话。' },
};

const row = (name, note, control) => `<div class="set-row"><div class="set-name"><span>${esc(name)}</span>${note ? `<small>${esc(note)}</small>` : ''}</div>${control}</div>`;
const busy = (text) => `<div class="now" role="status">${statusIcon('running')}${text}</div>`;
const failed = (text, act) => `<div class="set-bad" role="alert"><span>${esc(text)}</span><button class="btn small" data-set="${act}" data-key="${act}">重试</button></div>`;

class Settings {
  /** hooks：{changed(key) 某项偏好改了, open(sessionId)}；projectId 用来读可选的模型。 */
  constructor({ projectId, hooks, page }) {
    Object.assign(this, { projectId, hooks, models: new Map(), kept: { archived: { status: 'new', items: [] }, hidden: { status: 'new', items: [] } }, notify: { status: 'new' } });
    this.pages = [
      ['general', '常规'], can('newControls') && store.sources.length && projectId && ['new', '新会话'],
      (can('notifications') || can('badge')) && ['notify', '通知'], can('archivedAll') && ['archived', '已归档'], can('sessionHide') && ['hidden', '已移除'],
    ].filter(Boolean);
    this.page = this.pages.some(([id]) => id === page) ? page : 'general';
    this.box = sheet({
      title: '设置', cls: 'settings',
      html: `<div class="set-in"><div class="set-nav" role="tablist" aria-label="设置分类">${this.pages.map(([id, name]) => `<button role="tab" id="set-tab-${id}" data-set="page" data-id="${id}">${name}</button>`).join('')}</div><div class="set-page" id="setPage" role="tabpanel" tabindex="-1"></div></div>`,
      onClose: () => { this.closed = true; this.off(); },
    });
    this.view = $('#setPage', this.box);
    this.box.addEventListener('click', (e) => { const el = e.target.closest('[data-set]'); if (el && !el.matches('select')) this.act(el.dataset.set, el.dataset.id, el); });
    this.box.addEventListener('change', (e) => { if (e.target.matches('select')) this.setDefault(e.target.dataset.source, e.target.dataset.id, e.target.value); });
    $('.set-nav', this.box).addEventListener('keydown', (e) => this.onNavKey(e));
    this.off = on('prefs.changed', () => this.render());
    this.show(this.page);
    if (can('predictionSettings')) this.loadPrediction();
    $('[aria-selected="true"]', this.box).focus({ focusVisible: false });
  }

  show(page) {
    this.page = page;
    for (const tab of this.box.querySelectorAll('[role=tab]')) { const on = tab.dataset.id === page; tab.setAttribute('aria-selected', on); tab.tabIndex = on ? 0 : -1; }
    this.view.setAttribute('aria-labelledby', `set-tab-${page}`);
    this.view.scrollTop = 0;
    if (page === 'notify' && this.notify.status !== 'ready') this.loadNotify();
    if (KEPT[page]) this.loadKept(page);
    if (page === 'new') for (const s of store.sources) if (!this.models.get(s.id)?.controls) this.loadModels(s.id);
    this.render();
  }

  onNavKey(e) {
    const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const i = this.pages.findIndex(([id]) => id === this.page) + step;
    this.show(this.pages[(i + this.pages.length) % this.pages.length][0]);
    $('[aria-selected="true"]', this.box).focus();
  }

  render() {
    if (this.closed) return;
    const key = this.view.contains(document.activeElement) && document.activeElement.dataset.key;
    this.view.innerHTML = { general: () => this.generalHtml(), new: () => this.newHtml(), notify: () => this.notifyHtml(), archived: () => this.keptHtml('archived'), hidden: () => this.keptHtml('hidden') }[this.page]();
    if (key) ($(`[data-key="${CSS.escape(key)}"]:not(:disabled)`, this.view) || this.view).focus({ preventScroll: true });
  }

  act(name, id, el) {
    if (name === 'page') this.show(id);
    else if (name === 'pref') { const { to } = el.dataset; store.setPref({ [to]: id }); this.hooks.changed(to); this.render(); }
    else if (name === 'notify') this.setNotify(id, el.getAttribute('aria-checked') !== 'true');
    else if (name === 'prediction') this.loadPrediction({ enabled: id === 'on' });
    else if (name === 'prediction-model') this.loadPrediction({ model: id });
    else if (name === 'prediction-retry') this.loadPrediction();
    else if (name === 'notify-retry') this.loadNotify();
    else if (name === 'notify-system') call('notify.openSettings').catch(() => { this.notify.say = '没能打开系统设置'; this.render(); });
    else if (name === 'model-retry') this.loadModels(id);
    else if (name === 'kept-retry') this.loadKept(this.page);
    else if (name === 'kept-more') this.loadKept(this.page, true);
    else if (name === 'put-back') this.putBack(this.page, id);
    else if (name === 'open') { this.box.close(); this.hooks.open(id); }
  }

  /* ---------- 常规 ---------- */
  generalHtml() {
    return GENERAL.map(({ key, name, note, options, now }) => {
      const value = now();
      return row(name, typeof note === 'function' ? note() : note, `<div class="seg" role="group" aria-label="${name}">${options.map(([id, label]) => `<button data-set="pref" data-to="${key}" data-id="${id}" data-key="${key}-${id}" aria-pressed="${id === value}">${label}</button>`).join('')}</div>`);
    }).join('') + this.predictionHtml() + `<p class="set-foot">${esc(APP_NAME)}${store.version ? ` ${esc(store.version)}` : ''}</p>`;
  }

  async loadPrediction(patch = {}) {
    if (this.predictionPending || !can('predictionSettings')) return;
    this.predictionPending = true;
    try {
      this.prediction = await call('prediction.settings', patch);
      this.predictionFailed = false;
    } catch { this.predictionFailed = true; }
    finally {
      this.predictionPending = false;
      if (this.page === 'general') this.render();
    }
  }

  predictionHtml() {
    if (!can('predictionSettings')) return '';
    if (this.predictionFailed) return failed('无法读取或保存预测设置', 'prediction-retry');
    if (!this.prediction) return row('Codex 猜下一句', '', busy('正在读取'));
    const { enabled, model, available } = this.prediction;
    const choices = (action, title, items, current) => `<div class="seg" role="group" aria-label="${title}">${items.map(([id, label]) =>
      `<button data-set="${action}" data-id="${esc(id)}" data-key="${action}-${esc(id)}" aria-pressed="${current === id}">${esc(label)}</button>`).join('')}</div>`;
    const ready = available?.length && (model === 'auto' || available.includes(model));
    return row('Codex 猜下一句', ready ? '使用近期对话预测，消耗 Codex 额度' : '没有可用的预测模型，预测已停用',
      choices('prediction', 'Codex 猜下一句', [['on', '开启'], ['off', '关闭']], enabled ? 'on' : 'off')) +
      (available?.length ? row('预测模型', '', choices('prediction-model', '预测模型', [['auto', '自动'], ...available.map(id => [id, id])], model)) : '');
  }

  /* ---------- 新会话的默认模型 ---------- */
  async loadModels(source) {
    this.models.set(source, { status: 'loading' });
    this.render();
    try {
      const controls = await call('source.controls', { projectId: this.projectId, source });
      if (controls.model?.state === 'error') throw new Error('unread');
      this.models.set(source, { controls });
    } catch (error) { this.models.set(source, { error }); }
    if (this.page === 'new') this.render();
  }

  newHtml() {
    return `<p class="set-lead">只用在从${esc(APP_NAME)}新建的会话，不会改 agent 自己的设置，也不影响已有的会话。</p>${store.sources.map((s) => {
      const { controls, error } = this.models.get(s.id) || {};
      if (error) return `<div class="set-row">${esc(s.name)}${failed('没读到可选的模型', 'model-retry').replace('data-set=', `data-id="${esc(s.id)}" data-set=`)}</div>`;
      if (!controls) return row(s.name, '', busy('正在读取'));
      const want = store.prefs.newDefaults?.[s.id] || {};
      const chosen = want.model ? { ...controls, model: { ...controls.model, current: want.model } } : controls;
      const select = (kind, label) => {
        if (!controls[kind]?.settable) return '';
        const options = optionsOf(chosen, kind);
        if (!options.length) return '';
        const gone = want[kind] && !options.some((o) => o.id === want[kind]);
        const own = labelOf(kind, currentOf(controls, kind));
        let group;
        const list = options.map((o) => {
          const head = o.group === group ? '' : `${group ? '</optgroup>' : ''}${o.group ? `<optgroup label="${esc(o.group)}">` : ''}`;
          group = o.group;
          return `${head}<option value="${esc(o.id)}"${o.id === want[kind] ? ' selected' : ''}>${esc(labelOf(kind, o))}</option>`;
        }).join('') + (group ? '</optgroup>' : '');
        return `<label class="set-select"><span>${label}</span><select data-id="${kind}" data-source="${esc(s.id)}" data-key="d-${esc(s.id)}-${kind}" aria-label="${esc(s.name)}的默认${label}"><option value="">跟随 agent${own ? `（现在是 ${esc(own)}）` : ''}</option>${gone ? '<option value="" selected disabled>原来选的已经没有了</option>' : ''}${list}</select></label>`;
      };
      const body = select('model', '模型') + select('effort', '推理强度');
      return row(s.name, body ? '' : '这个 agent 不能在新建时选模型', body ? `<div class="set-selects">${body}</div>` : '');
    }).join('')}`;
  }

  setDefault(source, kind, value) {
    const own = { ...store.prefs.newDefaults?.[source] };
    if (value) own[kind] = value; else delete own[kind];
    // 换了模型以后，原来的强度可能用不了。
    if (kind === 'model') {
      const { controls } = this.models.get(source);
      const next = value ? { ...controls, model: { ...controls.model, current: value } } : controls;
      if (own.effort && !optionsOf(next, 'effort').some((o) => o.id === own.effort)) delete own.effort;
    }
    // 在这里改了默认，新会话页上次选的就不再盖过它。
    const { [source]: _, ...newPicks } = store.prefs.newPicks || {};
    store.setPref({ newDefaults: { ...store.prefs.newDefaults, [source]: own }, newPicks });
    this.hooks.changed('newDefaults');
    this.render();
  }

  /* ---------- 通知 ---------- */
  async loadNotify() {
    this.notify = { status: 'loading' };
    this.render();
    try { this.notify = { status: 'ready', ...await call('notify.get') }; } catch (error) { this.notify = { status: 'error', error }; }
    if (this.page === 'notify') this.render();
  }

  async setNotify(key, on) {
    if (this.notify.saving) return;
    Object.assign(this.notify, { saving: key, say: '' });
    this.render();
    try { this.notify = { status: 'ready', ...await call('notify.set', { [key]: on }) }; } catch (err) { this.notify.say = explain(err, 'settings'); }
    this.notify.saving = null;
    this.render();
  }

  notifyHtml() {
    const { notify: n } = this;
    if (n.status === 'error') return failed('没读到通知设置', 'notify-retry');
    if (n.status !== 'ready') return busy('正在读取');
    const blocked = n.permission === 'denied' && (n.done || n.waiting);
    return `${blocked ? '<div class="set-bad" role="status"><span>系统没有允许发通知，打开以后才会收到。</span><button class="btn small" data-set="notify-system" data-key="notify-system">打开系统设置</button></div>' : ''}${n.say ? `<p class="set-lead bad" role="alert">${esc(n.say)}</p>` : ''}${NOTIFY.filter((x) => can(x.cap)).map((x) => {
      const off = n.saving || (x.key === 'title' && !n.done && !n.waiting);
      return row(x.name, x.note, `<button class="switch" role="switch" aria-checked="${Boolean(n[x.key])}" aria-label="${x.name}" data-set="notify" data-id="${x.key}" data-key="n-${x.key}"${off ? ' disabled' : ''}><i></i></button>`);
    }).join('')}${can('notifications') ? '<p class="set-foot">正在看的会话不会通知。</p>' : ''}`;
  }

  /* ---------- 已归档、从列表移除：收起来的会话，可以放回去 ---------- */
  async loadKept(name, more = false) {
    const a = this.kept[name];
    if (a.status === 'loading') return;
    Object.assign(a, { status: 'loading', more });
    this.render();
    try {
      const page = await KEPT[name].load(more ? a.next : undefined);
      const ids = page.items.map((s) => s.id);
      Object.assign(a, { status: 'ready', items: more ? [...new Set([...a.items, ...ids])] : ids, next: page.next });
    } catch (error) { Object.assign(a, { status: 'error', error }); }
    if (this.page === name) this.render();
  }

  async putBack(name, id) {
    const a = this.kept[name];
    a.say = '';
    try {
      await store.mark(id, KEPT[name].change);
      a.items = a.items.filter((x) => x !== id);
    } catch (err) { a.say = explain(err, 'side'); }
    this.render();
  }

  keptHtml(name) {
    const a = this.kept[name], { empty, bad, back, allowed, lead } = KEPT[name];
    const list = a.items.map((id) => store.session(id)).filter(Boolean);
    if (a.status === 'error' && !list.length) return failed(bad, 'kept-retry');
    if (a.status !== 'ready' && !list.length) return busy('正在读取');
    if (!list.length) return `<p class="set-lead">${empty}</p>`;
    const more = a.status === 'loading' ? busy('正在读取更多') : a.status === 'error' ? failed('没读到更多', a.more ? 'kept-more' : 'kept-retry') : a.next ? '<button class="btn small" data-set="kept-more" data-key="kept-more">再看一些</button>' : '';
    return `${lead ? `<p class="set-lead">${lead}</p>` : ''}${a.say ? `<p class="set-lead bad" role="alert">${esc(a.say)}</p>` : ''}<ul class="set-list">${list.map((s) => `<li><button class="go" data-set="open" data-id="${esc(s.id)}" data-key="${esc(`open-${s.id}`)}"><span class="cut">${esc(s.title)}</span><small class="cut">${esc([store.project(s.projectId)?.name || '已移走的项目', store.source(s.source).name, when(s.updatedAt)].filter(Boolean).join(' · '))}</small></button>${allowed() ? `<button class="btn small" data-set="put-back" data-id="${esc(s.id)}" data-key="${esc(`un-${s.id}`)}" aria-label="${back}：${esc(s.title)}">${back}</button>` : ''}</li>`).join('')}</ul>${more}`;
  }
}

export const openSettings = (options) => new Settings(options);
