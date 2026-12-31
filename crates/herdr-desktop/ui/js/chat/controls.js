// 输入框底部的模型、强度、模式和上下文用量。选项全部来自接口，这里不认识任何 agent。
import { esc, icon, statusIcon } from '../lib/dom.js';
import { resetTime, tokens } from '../lib/format.js';
import { cap, item, openMenu, rule } from '../menu.js';

export const KIND = { model: '模型', effort: '推理强度', mode: '模式' };
const EFFORT = { low: '低', medium: '中', high: '高', xhigh: '很高', max: '最高' };
const PREFIX = { effort: '推理' }; // 光写“中”“高”看不出是什么
const SEARCH_FROM = 9;

/** 强度要跟着当前模型走。 */
export function optionsOf(controls, kind) {
  const all = controls?.[kind]?.options || [];
  if (kind !== 'effort') return all;
  const model = controls.model?.options.find((o) => o.id === controls.model.current);
  return model?.efforts ? all.filter((o) => model.efforts.includes(o.id)) : all;
}
export const currentOf = (controls, kind) => controls?.[kind]?.options.find((o) => o.id === controls[kind].current);
/** 来源给的强度多是英文，常见的几档换成中文，认不出的照原样。 */
export const labelOf = (kind, option) => (kind === 'effort' && EFFORT[option?.label?.toLowerCase()]) || option?.label;
const nameOf = (controls, kind) => { const { current, currentLabel } = controls[kind]; return labelOf(kind, currentOf(controls, kind) || (current && { label: currentLabel || current })); };
/** 列表还在读是 loading，这次没读到是 error，其余为空。 */
const stateOf = (controls, kind) => controls[kind].state || (controls[kind].lost ? 'error' : '');
/** 现在的模型没有强度可调。 */
const noEffort = (controls, kind) => kind === 'effort' && currentOf(controls, 'model')?.efforts?.length === 0;
const shows = (controls, kind) => Boolean(controls?.[kind] && !noEffort(controls, kind) && (stateOf(controls, kind) || controls[kind].current || optionsOf(controls, kind).length));
/** 新会话里现在这个模型的默认档，不知道就没有。来源给的 effort.default 只说它的默认模型。 */
export function defaultEffort(controls) {
  const { model, effort } = controls;
  const own = currentOf(controls, 'model')?.defaultEffort;
  const id = !model?.current || model.current === model.default ? effort.default ?? own : own;
  return optionsOf(controls, 'effort').some((o) => o.id === id) ? id : undefined;
}
/** 新会话里不知道默认是哪一档：由来源自己决定（auto 是它的名字，只有新会话页给）。 */
const autoOf = (controls, kind) => (kind === 'effort' && controls.auto && !stateOf(controls, kind) && !defaultEffort(controls) ? `由 ${controls.auto} 自己决定` : '');
/** 刚从牧云新建、没选强度、还没回答过的会话：用的就是来源的默认档（left 是来源的名字，由聊天页判断）。 */
const leftOf = (controls, kind) => (kind === 'effort' && controls.left && !stateOf(controls, kind) && !controls.effort.current ? `由 ${controls.left} 自己决定` : '');
/** 按钮上写“默认”的两种情况。 */
const byDefault = (controls, kind) => autoOf(controls, kind) || leftOf(controls, kind);
/** 已有的会话里，选项有、现在用的是哪个却没读到。 */
const unknownOf = (controls, kind) => kind !== 'mode' && !controls.auto && !leftOf(controls, kind) && !stateOf(controls, kind) && !controls[kind].current;
/** 同名的选项要标来源才分得开。 */
const originOf = (options, o) => (o?.group && options.some((x) => x !== o && x.label === o.label && x.group !== o.group) ? o.group : '');
const settable = (controls, kind) => controls[kind].settable && optionsOf(controls, kind).length > 0;
const isDefault = (controls, kind, id) => Boolean(id) && (kind === 'effort' && controls.auto ? defaultEffort(controls) : controls[kind].default) === id;
/** 点得开：能选，或者来源说了没读到、要说明和重试。只是这次没给（lost）的，等宿主再推。 */
const opens = (controls, kind) => shows(controls, kind) && (controls[kind].state === 'error' || settable(controls, kind));
/** 选好的模型在新列表里没有了：名字留着，不拿别的顶替，等用户重新选。 */
const goneOf = (controls, kind) => kind === 'model' && Boolean(controls.gone);
/** 还没有选项时先占着位置。 */
export const waitingControls = (state) => ({ model: { state, options: [], settable: false }, effort: { state, options: [], settable: false }, can: {} });

/** 新会话换了模型以后强度跟着变：用户自己选过、还能用的不动，否则回到这个模型的默认档，不知道是哪一档就空着。 */
export function effortFor(controls, touched) {
  const { current } = controls.effort;
  return touched && optionsOf(controls, 'effort').some((o) => o.id === current) ? current : defaultEffort(controls);
}

/** 名字太长时先省前后的字，“Opus 5.6”这样的名字和版本号留着。 */
function nameHtml(text, tail = '', pre = '') {
  const m = /(?:[A-Za-z]+|\p{Script=Han}+)[\s-]?\d+(?:[.-]\d{1,2}(?!\d))*/u.exec(text);
  if (!m) return `<span class="cut">${pre && `<span class="pre">${pre}</span> `}${esc(text)}${tail}</span>`;
  const rest = text.slice(m.index + m[0].length) + tail;
  return `<span class="full-name">${pre && `<span class="pre">${pre} </span>`}${m.index ? `<span class="cut">${esc(text.slice(0, m.index))}</span>` : ''}<span class="ver">${esc(m[0])}</span>${rest ? `<span class="cut">${esc(rest)}</span>` : ''}</span>`;
}
/** 牧云里现在能不能换这一项。 */
export const canPick = (controls, kind) => Object.hasOwn(KIND, kind) && shows(controls, kind) && Boolean(settable(controls, kind));

function picker(controls, kind, setting) {
  if (!shows(controls, kind)) return '';
  const name = nameOf(controls, kind);
  const state = stateOf(controls, kind);
  const tail = goneOf(controls, kind) ? '（选不了）' : isDefault(controls, kind, controls[kind].current) ? '（默认）' : '';
  const auto = !name && byDefault(controls, kind);
  const unknown = unknownOf(controls, kind);
  const origin = originOf(optionsOf(controls, kind), currentOf(controls, kind));
  const say = `${KIND[kind]}：${name ? esc(name) + tail + (origin && `，来自 ${esc(origin)}`) : auto ? `默认，${esc(auto)}` : state === 'loading' ? '正在读取' : state ? '现在读不到' : '还没读到现在用的'}`;
  // 不知道现在用的是哪个就照实说，不猜，也不能只写“推理强度”四个字。
  const shown = name || auto ? nameHtml(name || '默认', tail, PREFIX[kind])
    : `<span class="cut">${state || unknown ? `<span class="pre">${PREFIX[kind] || KIND[kind]}</span> ${unknown ? '未知' : state === 'loading' ? '正在读取' : '没读到'}` : KIND[kind]}</span>`;
  const lead = setting === kind ? statusIcon('running') : kind === 'mode' ? icon('mode') : '';
  const risky = currentOf(controls, kind)?.risky ? ' risky' : '';
  if (!opens(controls, kind) || (setting && state)) return `<span class="ctl fixed${risky}" data-kind="${kind}" title="${say}">${lead}${shown}</span>`;
  return `<button class="ctl${risky}" data-do="ctl" data-id="${kind}" data-kind="${kind}" data-key="ctl-${kind}" aria-haspopup="menu" aria-label="${say}" title="${say}"${setting ? ' aria-disabled="true"' : ''}>${lead}${shown}${icon('chev', 'chev')}</button>`;
}

const quotaOf = (controls) => (Array.isArray(controls?.quota) ? controls.quota : []);

function usage(controls) {
  const u = controls?.usage;
  if (!u) return quotaOf(controls).length ? '<button class="ctl use" data-do="usage" data-key="ctl-usage" aria-haspopup="menu" aria-label="用量" title="用量">用量</button>' : '';
  const part = u.total ? Math.min(1, u.used / u.total) : null;
  const say = part === null ? `上下文已用 ${tokens(u.used)}` : `上下文已用 ${Math.round(part * 100)}%`;
  const full = part >= 0.85 ? ' full' : '';
  const shape = part === null ? tokens(u.used)
    : `<svg class="ring" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6"/><circle class="part" cx="8" cy="8" r="6" pathLength="100" stroke-dasharray="${Math.max(2, part * 100)} 100"/></svg>`;
  return `<button class="ctl use${full}" data-do="usage" data-key="ctl-usage" aria-haspopup="menu" aria-label="${say}" title="${say}">${shape}</button>`;
}

export const leftHtml = (controls, setting) => picker(controls, 'mode', setting);

/** 没有可调的模型时，退回只显示名字。 */
export function rightHtml(controls, setting, { agent, model }) {
  const main = shows(controls, 'model') ? picker(controls, 'model', setting) + picker(controls, 'effort', setting)
    : `<span class="ctl fixed" data-kind="model"><b>${esc(agent)}</b>${model ? `<span class="cut">${esc(model)}</span>` : ''}</span>`;
  const kinds = ['model', 'effort', 'mode'].filter((k) => opens(controls, k));
  // 窄窗口只留这一个按钮，由样式决定显示哪一组。
  const now = kinds.map((k) => (nameOf(controls, k) ? `${KIND[k]}：${esc(nameOf(controls, k))}` : byDefault(controls, k) ? `${KIND[k]}：默认` : unknownOf(controls, k) ? `${KIND[k]}：未知` : KIND[k])).join('，');
  const all = kinds.length ? `<button class="ctl all" data-do="ctl-all" data-key="ctl-all" aria-haspopup="menu" aria-label="${now}" title="${now}"${setting ? ' aria-disabled="true"' : ''}>${setting ? statusIcon('running') : icon('sliders')}<span class="cut">${esc(shows(controls, 'model') ? nameOf(controls, 'model') || '模型' : KIND[kinds[0]])}</span>${icon('chev', 'chev')}</button>` : '';
  return `${usage(controls)}<span class="wide">${main}</span>${all}`;
}

/** retry：这里能不能重新读；term：旁边有没有终端可看；note：不管它会怎样。 */
function optionsHtml(controls, kind, { retry, term, note } = {}) {
  if (stateOf(controls, kind) === 'error') {
    return `<div class="none" role="status" data-still>这次没读到${KIND[kind]}的选项${note ? `。${note}` : ''}</div>${retry ? item({ run: 'ctl-retry', label: '重新读取', lead: icon('reload') }) : ''}${term ? item({ run: 'view', id: 'term', label: '去终端看', lead: icon('term') }) : ''}`;
  }
  let group;
  const { current } = controls[kind];
  const other = current && !currentOf(controls, kind) ? item({ label: nameOf(controls, kind), note: goneOf(controls, kind) ? '现在选不了，请选别的' : '现在用的，不在可选的里面', checked: true, disabled: true, full: true }) : '';
  const auto = autoOf(controls, kind) ? item({ run: 'ctl-set', id: '', to: kind, label: '默认', note: autoOf(controls, kind), checked: !current, full: true }) : '';
  const why = leftOf(controls, kind) ? `新建时没有选，${leftOf(controls, kind)}。` : unknownOf(controls, kind) ? `还没读到这个会话现在用的${KIND[kind]}，所以没有打勾。` : '';
  const lost = why && `<div class="why" role="status">${esc(why)}选一项会直接换过去。</div>`;
  const options = optionsOf(controls, kind);
  return lost + auto + other + options.map((o) => {
    const head = o.group && o.group !== group ? cap(o.group) : '';
    group = o.group;
    return head + item({ run: 'ctl-set', id: o.id, to: kind, label: `${labelOf(kind, o)}${isDefault(controls, kind, o.id) ? '（默认）' : ''}`, note: [originOf(options, o), o.note].filter(Boolean).join(' · '), checked: o.id === current, full: true });
  }).join('');
}

/** get 取最新的选项：菜单开着时列表可能换新。 */
export function openPicker(anchor, get, kind, help) {
  const controls = get();
  const many = optionsOf(controls, kind).length >= SEARCH_FROM;
  const html = () => `${many ? '' : cap(KIND[kind])}${optionsHtml(get(), kind, help)}`;
  openMenu(anchor, html(), { live: () => (opens(get(), kind) ? html() : null), up: true, align: kind === 'mode' ? 'start' : 'end', label: KIND[kind], search: many ? `搜索${KIND[kind]}` : '' });
}

export function openAll(anchor, get, help) {
  const controls = get();
  const kinds = ['model', 'effort', 'mode'].filter((k) => opens(controls, k));
  openMenu(anchor, kinds.map((k) => item({ sub: k, label: KIND[k], note: nameOf(controls, k) || (stateOf(controls, k) ? '没读到' : byDefault(controls, k) ? '默认' : unknownOf(controls, k) ? '未知' : '') })).join(''), {
    up: true, align: 'end', submenus: Object.fromEntries(kinds.map((k) => [k, () => (opens(get(), k) ? optionsHtml(get(), k, help) : '<div class="none" role="status">正在读取</div>')])), live: () => null,
  });
}

export function openUsage(anchor, controls) {
  const u = controls.usage;
  const quota = quotaOf(controls).map((q) => {
    const part = Number.isFinite(q.percent) ? Math.max(0, Math.min(100, q.percent)) : null;
    const say = [q.value, part === null ? '' : `已用 ${Math.round(part)}%`].filter(Boolean).join('，');
    return `<div class="use-info"><b>${esc(q.label)}</b><span>${esc(say)}</span>${part === null ? '' : `<i class="meter"><i style="width:${part}%"></i></i>`}${q.resetsAt ? `<small>${resetTime(q.resetsAt)}重置</small>` : ''}</div>`;
  }).join('');
  if (!u) { openMenu(anchor, quota, { up: true, align: 'end', label: '用量', role: 'dialog' }); return; }
  const part = u.total ? Math.round(Math.min(1, u.used / u.total) * 100) : null;
  openMenu(anchor, `<div class="use-info"><b>上下文${part === null ? '' : `已用 ${part}%`}</b><span>${u.total ? `${tokens(u.used)} / ${u.approximate === true ? '约 ' : ''}${tokens(u.total)}` : `已用 ${tokens(u.used)}`}</span>${part === null ? '' : `<i class="meter"><i style="width:${part}%"></i></i>`}</div>${quota ? rule + quota : ''}${controls.can?.compact ? rule + item({ run: 'compact', label: '压缩上下文', note: '把前面的对话整理成摘要，腾出空间' }) : ''}`, { up: true, align: 'end', label: '上下文用量' });
}
