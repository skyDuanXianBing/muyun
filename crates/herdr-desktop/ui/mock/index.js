// 演示用的宿主：和 Rust 端实现同一套接口（见 ../bridge.md），数据都是假的。
import { COMMANDS, PROMPTS, controlsOf, newControlsOf } from './agents.js';
import { DRAFT_SESSIONS, PROJECTS, SHOT, SOURCES, TAGS } from './data.js';
import { mountDraftBar } from './draft-bar.js';
import { fits } from './manage.js';
import { originalHandlers } from './originals.js';
import { reviewHandlers } from './review.js';
import { sideHandlers } from './side.js';
import { fs } from './files.js';
import { terminalLines } from './terminal-text.js';

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const fail = (code, extra) => { throw { code, ...extra }; };
const KINDS = { read: 'read', run: 'run', edit: 'edit' };
const SOURCE_ID = Object.fromEntries(SOURCES.map((s) => [s.name, s.id]));
const clone = (v) => JSON.parse(JSON.stringify(v));

function timeOf(text) {
  const now = Date.now();
  const n = parseInt(text, 10);
  if (text === '刚刚') return now - 5000;
  if (text.endsWith('分')) return now - n * 60000;
  if (text.endsWith('小时')) return now - n * 3600000;
  if (text === '昨天') return new Date(now).setHours(0, 0, 0, 0) - 6 * 3600000;
  const [m, d] = text.split('/').map(Number);
  return new Date(new Date(now).getFullYear(), m - 1, d, 15).getTime();
}

const count = (diff, sign) => diff.split('\n').filter((l) => l[0] === sign).length;

/** 界面稿里的条目 → 接口里的消息。连续的助手条目合成一条。 */
function toMessages(log, sid) {
  const out = [];
  log.forEach((it, i) => {
    const id = `${sid}-${i}`;
    if (it.t === 'user') {
      out.push({ id, role: 'user', state: 'done', blocks: [...(it.shot ? [{ id: `${id}s`, type: 'image', name: '座位图.png', url: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(SHOT)}` }] : []), { id: `${id}p`, type: 'plain', text: it.text }] });
      return;
    }
    const block = {
      text: () => ({ type: 'text', md: it.md }),
      tools: () => ({ type: 'tools', calls: it.calls.map((c) => ({ kind: KINDS[c.k] || 'other', target: c.at, note: c.note, output: c.out, state: 'done' })) }),
      files: () => ({ type: 'files', files: it.files.map((f) => ({ path: f.path, added: count(f.diff, '+'), removed: count(f.diff, '-'), diff: f.diff })) }),
      ask: () => ({ type: 'ask', what: it.what, why: it.why, detail: it.cmd }),
      note: () => ({ type: 'notice', text: it.text }),
    }[it.t]();
    const last = out.at(-1);
    if (last?.role === 'assistant') last.blocks.push({ id, ...block });
    else out.push({ id, role: 'assistant', state: 'done', blocks: [{ id, ...block }] });
  });
  return out;
}

function longLog(n) {
  const bodies = [
    '已经归到“2026/03”。这一批共 42 张，其中 3 张没有拍摄日期。',
    '重复的有 6 组，按清晰度各留一张：\n\n| 组 | 张数 | 保留 |\n|---|---:|---|\n| 海边 | 4 | IMG_0031 |\n| 晚饭 | 2 | IMG_0077 |',
    '脚本改成下面这样，遇到同名文件会加序号：\n\n```python\ndef target(path, taken):\n    name = path.stem\n    for n in range(1, 100):\n        out = folder(taken) / f"{name}-{n}{path.suffix}"\n        if not out.exists():\n            return out\n```\n\n重新跑了一遍，没有覆盖任何文件。',
    '- 检查了文件头里的时间\n- 和文件夹名对了一遍\n- 有 2 张时区不对，已经按当地时间改正\n\n其余照片不用动。',
  ];
  return Array.from({ length: n }, (_, i) => (i % 2 === 0
    ? { id: `long-${i}`, role: 'user', state: 'done', blocks: [{ id: 'p', type: 'plain', text: `第 ${i / 2 + 1} 批照片整理一下${i % 6 === 0 ? '，有重复的先别删，告诉我是哪几张，再说说你是怎么判断的' : ''}。` }] }
    : { id: `long-${i}`, role: 'assistant', state: 'done', blocks: [...(i % 10 === 1 ? [{ id: 't', type: 'tools', calls: [{ kind: 'run', target: `python sort.py --batch ${(i + 1) / 2}`, note: '3 秒', output: '42 files', state: 'done' }] }] : []), { id: 'x', type: 'text', md: bodies[(i >> 1) % 4] }] }));
}

// 左栏的高度和收起，演示页刷新后也留着，和应用重开一样；别的照旧从头来。
const SIDE = 'muyun-demo-side';
function keptSide() { try { return JSON.parse(localStorage.getItem(SIDE)) || {}; } catch { return {}; } }
function keepSide({ runningShare, foldedRunning }) { try { localStorage.setItem(SIDE, JSON.stringify({ runningShare, foldedRunning })); } catch { /* 存不了就算了 */ } }

export async function createHost(emit) {
  const flags = { hang: false, failRead: new Set(), failHistory: new Set(), failResume: false };
  const records = new Map();
  const point = (m) => ({ ...m, point: `pt-${m.id}` }); // 来源里的位置：能从这里编辑、重新生成或分叉
  let prefs = { openProjects: ['seat'], lastSession: 's1', ...keptSide() };
  const kept = new Map(Object.entries(globalThis.demoDrafts || {})); // 上次运行留下的草稿
  const draftId = ({ sessionId, projectId }) => sessionId || `new:${projectId}`;
  let shown = null;
  let serial = 0;
  const used = new Set();

  for (const d of DRAFT_SESSIONS) {
    const source = SOURCE_ID[d.src];
    records.set(d.id, {
      session: { id: d.id, projectId: d.p, source, title: d.title, updatedAt: timeOf(d.when), live: Boolean(d.state), ...(d.state ? { state: d.state } : {}) },
      messages: (d.long ? longLog(d.long) : toMessages(d.log, d.id)).map(point),
      activity: d.doing ? { text: d.doing, since: Date.now() - d.sec * 1000 } : null,
      suggestion: d.suggestion ? { id: `sg-${d.id}`, text: d.suggestion } : null,
      binding: `b-${d.id}`, seq: 0, queue: [], tasks: [], prompt: d.id === 's1' ? clone(PROMPTS.run) : null, controls: controlsOf(source, Boolean(d.state)),
    });
  }

  const get = (id) => records.get(id) || fail('not_found');
  const agents = () => [...records.values()].filter((r) => r.session.live).map((r) => clone(r.session));
  const emitAgents = () => emit('agents.changed', { agents: agents() });
  const projectOf = (id) => PROJECTS.find((p) => p.id === id);

  /** 改记录并通知页面。change 里可以有 ops、state、activity、suggestion。 */
  function patch(r, { ops = [], state, activity, suggestion, ...live } = {}) {
    for (const op of ops) {
      const at = r.messages.findIndex((m) => m.id === (op.message?.id || op.messageId));
      if (op.op === 'remove') r.messages.splice(at, 1);
      else if (op.op === 'text') r.messages[at].blocks.find((b) => b.id === op.blockId).md += op.append;
      else if (at >= 0) r.messages[at] = clone(op.message);
      else r.messages.push(clone(op.message));
    }
    if (state) Object.assign(r.session, { state, live: true, updatedAt: Date.now() });
    if (activity !== undefined) r.activity = activity;
    if (suggestion !== undefined) r.suggestion = suggestion;
    Object.assign(r, live); // controls、queue、prompt
    r.seq += 1;
    if (shown === r.session.id) emit('session.patch', clone({ sessionId: r.session.id, binding: r.binding, seq: r.seq, ops, session: r.session, ...(activity !== undefined ? { activity } : {}), ...(suggestion !== undefined ? { suggestion } : {}), ...live }));
    if (state) emitAgents();
  }

  const REPLY = '好的，我按这个思路改。\n\n先看了 booking/services.py:31 的写入部分，再补上对应的检查：\n\n```python\ndef can_book(user, slot):\n    return user.active_bookings(slot).count() < LIMIT\n```\n\n| 检查 | 结果 |\n|---|---|\n| 重复预约 | 已拦下 |\n| 超出上限 | 已拦下 |\n\n```mermaid\nflowchart LR\n  A[提交] --> B{超出上限}\n  B -->|是| C[提示]\n  B -->|否| D[写入]\n```\n\n改动都在本地，还没有提交。';

  async function reply(r) {
    const run = r.run = Symbol('run');
    const going = () => r.run === run;
    const id = `m${++serial}`;
    const tools = (state) => ({ id: 't', type: 'tools', calls: [{ kind: 'read', target: 'booking/services.py', note: state === 'running' ? '' : '118 行', output: 'def create_booking(...)', state }] });
    patch(r, { state: 'running', activity: { text: '正在读取文件', since: Date.now() }, suggestion: null });
    await wait(500);
    if (!going()) return;
    patch(r, { ops: [{ op: 'upsert', message: { id, role: 'assistant', state: 'streaming', blocks: [tools('running')] } }] });
    await wait(700);
    if (!going()) return;
    patch(r, { activity: { text: '正在写回复', since: Date.now() }, ops: [{ op: 'upsert', message: { id, role: 'assistant', state: 'streaming', blocks: [tools('done'), { id: 'x', type: 'text', md: '' }] } }] });
    for (let i = 0; i < REPLY.length; i += 9) {
      await wait(flags.replyStep || 30);
      if (!going()) return;
      patch(r, { ops: [{ op: 'text', messageId: id, blockId: 'x', append: REPLY.slice(i, i + 9) }] });
    }
    patch(r, { state: 'done', activity: null, suggestion: { id: `sg-${id}`, text: '把上限做成可以按阅览室设置' }, ops: [{ op: 'upsert', message: point({ ...clone(r.messages.find((m) => m.id === id)), state: 'done' }) }] });
    if (r.session.provisional) rename(r);
    else if (r.queue.length && !r.queue[0].pausedReason) {
      await wait(300);
      const [next, ...queue] = r.queue;
      if (!next) return;
      patch(r, { queue, ops: [{ op: 'upsert', message: userMessage(next.clientId, next.text, next.files || []) }] });
      reply(r);
    }
  }

  /** 排队或插话。插话稍后就进入对话，不打断正在做的事。 */
  function enqueue(r, { clientId, text, attachments, delivery }) {
    const entry = { id: `q${++serial}`, clientId, text, attachments: attachments.length, files: attachments, delivery, removable: delivery === 'queue', editable: delivery === 'queue', movable: delivery === 'queue', resumable: false };
    patch(r, { queue: [...r.queue, entry] });
    if (delivery === 'steer') setTimeout(() => { if (r.queue.includes(entry)) patch(r, { queue: r.queue.filter((q) => q !== entry), ops: [{ op: 'upsert', message: userMessage(clientId, text, attachments) }] }); }, flags.steerLag || 900);
    return { status: 'queued', delivery };
  }

  /** 回答完确认：允许就继续跑，拒绝就停下。 */
  function afterAnswer(r, allowed, say) {
    const last = clone(r.messages.at(-1));
    last.blocks = last.blocks.filter((b) => b.type !== 'ask');
    if (!allowed) last.blocks.push({ id: `no${++serial}`, type: 'notice', text: say });
    patch(r, { prompt: null, ...(allowed ? {} : { state: 'idle', activity: null }), ops: [{ op: 'upsert', message: last }] });
    if (allowed) reply(r).then(redraw);
    redraw();
  }

  function rename(r) {
    const from = r.session.id;
    const to = `real-${from}`;
    records.delete(from);
    delete r.session.provisional;
    r.session.id = to;
    records.set(to, r);
    if (shown === from) shown = null;
    if (kept.has(from)) { if (!kept.has(r.session.id)) kept.set(r.session.id, kept.get(from)); kept.delete(from); }
    emit('session.renamed', { from, session: clone(r.session) });
    emitAgents();
    emit('history.changed', { projectId: r.session.projectId });
  }

  const userMessage = (clientId, text, attachments) => point({ id: `u${++serial}`, clientId, role: 'user', state: 'done', blocks: [...attachments.map((a, i) => ({ id: `a${i}`, type: 'image', name: a, url: files.get(a)?.url })), ...(text ? [{ id: 'p', type: 'plain', text }] : [])] });
  const files = new Map();

  async function readFile(path) {
    const { error, size, delay, data } = fs.read(path);
    await wait(delay || 25);
    if (error) fail(error, { size });
    return data;
  }

  /** 列目录和搜索的范围：给了项目就只认它的，没给就要落在某个已知项目里。 */
  const inRange = (what, path, projectId) => {
    log.push([`files.${what}`, { path, projectId }]);
    const owners = projectId ? PROJECTS.filter((p) => p.id === projectId) : PROJECTS;
    if (projectId && !owners.length) fail('not_found');
    if (!owners.some((p) => { const root = p.browseRoot || p.path; return path === root || path.startsWith(`${root}/`); })) fail('denied');
  };
  const side = sideHandlers({ drafts: kept, projects: PROJECTS, tags: TAGS, records, get, emit, emitAgents, fail, wait, flags, log: (...x) => log.push(x), note: (t) => note(t), patch: (r, c) => patch(r, c) });

  const originals = originalHandlers({ get, fail, wait, flags, log: (...x) => log.push(x), patch: (r, c) => patch(r, c) });
  const review = reviewHandlers({ projects: PROJECTS, records, get, emit, emitAgents, fail, wait, flags, reply, userMessage, log: (...x) => log.push(x), note: (t) => note(t), patch: (r, c) => patch(r, c), restart: (r) => { r.seq = 0; r.binding += '+'; emit('session.reset', { sessionId: r.session.id }); } });

  const HANDLERS = {
    'app.init': async () => ({ version: '演示', sources: clone(SOURCES), ...side.tree(), agents: agents(), prefs: clone(prefs), window: { fullscreen: false, ...globalThis.demoWindow }, capabilities: { submit: true, drafts: true, messageImage: true, messageOutput: true, create: true, attachments: true, attachmentLimits: { types: ['image/png', 'image/jpeg', 'image/webp'], maxFiles: 8, maxBytes: 20 * 1048576, maxTotalBytes: 80 * 1048576 }, completeFiles: true, newControls: true, controlsRefresh: true, ...side.capabilities, ...review.capabilities, ...globalThis.demoCapabilities } }),
    'app.openUrl': async ({ url }) => { log.push(['openUrl', url]); note(`默认浏览器会打开：${url}`); return {}; },
    'clipboard.write': async ({ text }) => { log.push(['copy', text]); navigator.clipboard?.writeText(text).catch(() => {}); return {}; },
    'prefs.set': async ({ patch: p }) => { prefs = { ...prefs, ...p }; keepSide(prefs); return {}; },
    'draft.get': async (at) => { await wait(flags.draftLag || 5); const draft = kept.get(draftId(at)); return draft ? { draft: clone(draft) } : {}; },
    'draft.set': async ({ text, files, unsure, ...at }) => { log.push(['draft', draftId(at), text]); if (text) kept.set(draftId(at), { text, ...(files ? { files } : {}), ...(unsure ? { unsure } : {}) }); else kept.delete(draftId(at)); return {}; },
    'app.closeReady': async () => { log.push(['closeReady']); return {}; },
    'theme.set': async () => ({}),
    'window.drag': async () => ({}),
    'window.zoom': async () => ({}),

    'history.list': async ({ projectId, cursor, limit, archived, filter, cc101 }) => {
      if (cc101) log.push(['past', projectId, cc101]);
      await wait(flags.historyLag || 60);
      // 没开 cc101：{lag, error, ready}。ready 以后普通请求也读得到。
      const { past } = flags;
      if (cc101 && past) { await wait(past.lag || 300); past.ready = !past.error; }
      const without = past && !past.ready ? { cc101NeedsWindow: true, failed: ['cc101'], ...(cc101 && past.error ? { cc101Error: past.error } : {}) } : {};
      while (flags.hang && projectId === 'recipe') await wait(100);
      if (flags.failHistory.delete(projectId)) fail('unavailable');
      const mine = [...records.values()].map((r) => r.session).filter((s) => s.projectId === projectId && !s.hidden && fits(s, filter) && !(without.failed && s.source === 'cc101' && !s.live) && !(flags.empty && projectId === 'sand'));
      const away = mine.filter((s) => s.archived).length;
      const all = mine.filter((s) => Boolean(s.archived) === Boolean(archived)).sort((a, b) => Boolean(b.pinned) - Boolean(a.pinned) || b.updatedAt - a.updatedAt);
      const from = Number(cursor) || 0;
      return { items: clone(all.slice(from, from + limit)), total: all.length, archivedTotal: away, ...(from + limit < all.length ? { next: String(from + limit) } : {}), ...without, ...flags.history };
    },
    'history.search': async ({ query }) => {
      await wait(40);
      const q = query.toLowerCase();
      const projectIds = PROJECTS.filter((p) => p.name.toLowerCase().includes(q)).map((p) => p.id);
      return { projectIds, sessions: clone([...records.values()].map((r) => r.session).filter((s) => !s.hidden).filter((s) => s.title.toLowerCase().includes(q) || projectIds.includes(s.projectId))) };
    },
    ...side.handlers,
    ...review.handlers,
    ...originals.handlers,

    'session.open': async ({ sessionId, limit }) => {
      const r = get(sessionId);
      if (flags.unproven && r.session.provisional) { log.push(['prove', sessionId]); fail('first_message'); }
      shown = sessionId;
      await wait(flags.openLag || 80);
      while (flags.hang && r.session.projectId === 'recipe') await wait(100);
      if (flags.failRead.delete(sessionId)) fail(flags.readError || 'unavailable');
      const from = Math.max(0, r.messages.length - limit);
      return clone({ session: r.session, binding: r.binding, seq: r.seq, messages: r.messages.slice(from), ...(from ? { before: String(from) } : {}), activity: r.activity, suggestion: r.suggestion, controls: r.controls, queue: r.queue, prompt: r.prompt, tasks: r.tasks });
    },
    'session.read': async ({ sessionId, before, limit }) => {
      await wait(30);
      const r = get(sessionId);
      const to = Number(before), from = Math.max(0, to - limit);
      return clone({ messages: r.messages.slice(from, to), ...(from ? { before: String(from) } : {}) });
    },
    'session.close': async ({ sessionId }) => { if (shown === sessionId) shown = null; return {}; },
    'session.send': async ({ sessionId, clientId, text, attachments, delivery = 'now', clearDraft, command }) => {
      const r = get(sessionId);
      if (used.has(clientId)) fail('duplicate_request'); // 和真的宿主一样：一个点击编号只用一次
      used.add(clientId);
      const once = flags.refuse;
      if (once && !(once.code === 'terminal_draft' && clearDraft)) {
        await wait(once.lag || 120);
        if (!once.keep) flags.refuse = null;
        log.push(['refused', delivery]);
        fail(once.code, once);
      }
      flags.refuse = null;
      if (command || clearDraft) log.push(['how', { command, clearDraft }]);
      if (r.session.state === 'waiting') fail('blocked');
      if (flags.mute) { log.push(['mute', clientId]); return new Promise(() => {}); }
      if (flags.delivery) {
        log.push(['send', clientId]);
        const status = flags.delivery;
        await wait(350);
        if (['busy', 'blocked', 'resume_failed'].includes(status)) fail(status);
        return { status };
      }
      if (!r.session.live) {
        await wait(1100);
        if (flags.failResume) fail('resume_failed');
        r.controls = controlsOf(r.session.source);
        patch(r, { controls: r.controls });
      } else await wait(60);
      if (r.session.state === 'running' || r.late) return delivery === 'now' ? fail('agent_working') : enqueue(r, { clientId, text, attachments, delivery });
      log.push(['written', text]);
      patch(r, { ops: [{ op: 'upsert', message: userMessage(clientId, text, attachments) }] });
      // 状态比写入晚到：其实已经在跑，页面看到的还是上一轮的。
      if (flags.lag) { r.late = true; setTimeout(() => { r.late = false; reply(r); }, flags.lag); } else reply(r);
      return { status: 'written' };
    },
    'session.stop': async ({ sessionId }) => {
      const r = get(sessionId);
      r.run = null;
      const last = clone(r.messages.at(-1));
      last.state = 'done';
      last.blocks = last.blocks.filter((b) => b.type !== 'ask');
      last.blocks.push({ id: `stop${++serial}`, type: 'notice', text: '已停止' });
      await wait(150);
      patch(r, { state: 'idle', activity: null, prompt: null, ops: [{ op: 'upsert', message: last }] });
      if (flags.stopLag) await wait(flags.stopLag); // 已经空闲，后台还在核对
      return { status: 'stopped', ...(flags.stopReason ? { reason: flags.stopReason } : {}) };
    },
    'controls.set': async ({ sessionId, confirm, ...change }) => {
      const r = get(sessionId);
      await wait(flags.setLag || 450);
      const kind = ['model', 'effort', 'mode'].find((k) => change[k]);
      const option = r.controls[kind]?.options.find((o) => o.id === change[kind]) || fail('option_gone');
      if (option.risky && !confirm) fail('needs_confirm');
      if (flags.dialog) { // 终端弹出别的确认框：退回原模型，或者退不回去
        const { reason, stuck } = flags.dialog;
        const { mode, ...rest } = clone(r.controls);
        patch(r, { controls: rest, state: 'waiting' });
        while (flags.dialog.hold) await wait(30);
        if (stuck) return { status: 'uncertain', reason, controls: rest };
        patch(r, { controls: { ...rest, mode }, state: 'idle' });
        fail('unsupported', { reason });
      }
      log.push(['set', kind, option.id, Boolean(confirm)]);
      if (flags.unsure) return { status: 'uncertain', controls: clone(r.controls) };
      if (flags.setFail) fail(flags.setFail);
      if (flags.choice) { patch(r, { state: 'waiting' }); return { status: 'unchanged', reason: 'needs_choice' }; }
      if (flags.unset) return { status: 'unchanged', ...flags.unset };
      const controls = clone(r.controls);
      controls[kind].current = option.id;
      if (kind === 'model' && controls.effort) controls.effort.current = !option.efforts ? controls.effort.current || 'high' : option.efforts.includes(controls.effort.current) ? controls.effort.current : option.efforts.at(-1);
      patch(r, { controls });
      return { status: 'applied', ...(flags.reread ? { reason: 'rereads_history' } : {}), controls: clone(controls) };
    },
    'source.controls': async ({ source, refresh, projectId }) => {
      log.push(['source.controls', source, Boolean(refresh), projectId]);
      await wait(flags.sourceLag || 120);
      if (flags.sourceFail) fail(flags.sourceFail);
      const c = newControlsOf(source);
      if (flags.newModels) c.model.options = flags.newModels;
      if (flags.modelsUnread) c.model = { options: [], settable: false, state: 'error' };
      return c;
    },
    'controls.refresh': async ({ sessionId }) => {
      const r = get(sessionId);
      log.push(['controls.refresh', sessionId]);
      const bad = ['model', 'effort', 'mode'].some((k) => r.controls[k]?.state);
      await wait(flags.sourceLag || 300);
      if (flags.sourceFail) fail(flags.sourceFail);
      if (bad) patch(r, { controls: { ...controlsOf(r.session.source), usage: r.controls.usage } });
      if (flags.newModels) patch(r, { controls: { ...r.controls, model: { ...r.controls.model, options: flags.newModels } } });
      return { controls: clone(r.controls) };
    },
    'queue.remove': async ({ sessionId, queueId }) => {
      const r = get(sessionId);
      await wait(150);
      if (!r.queue.some((q) => q.id === queueId)) fail('queue_gone');
      patch(r, { queue: r.queue.filter((q) => q.id !== queueId) });
      return {};
    },
    'queue.edit': async ({ sessionId, queueId, text }) => {
      const r = get(sessionId);
      await wait(150);
      if (flags.queueFail) fail(flags.queueFail);
      if (!r.queue.some((q) => q.id === queueId)) fail('queue_gone');
      log.push(['queue.edit', queueId, text]);
      patch(r, { queue: r.queue.map((q) => (q.id === queueId ? { ...q, text } : q)) });
      return {};
    },
    'queue.move': async ({ sessionId, queueId, index }) => {
      const r = get(sessionId);
      await wait(150);
      if (flags.queueFail) fail(flags.queueFail);
      const own = r.queue.find((q) => q.id === queueId) || fail('queue_gone');
      log.push(['queue.move', queueId, index]);
      const queue = r.queue.filter((q) => q !== own);
      queue.splice(index, 0, own);
      patch(r, { queue: queue.map((q, i) => ({ ...q, resumable: Boolean(q.pausedReason) && i === 0 })) });
      return {};
    },
    'queue.resume': async ({ sessionId, queueId }) => {
      const r = get(sessionId);
      await wait(200);
      if (flags.queueFail) fail(flags.queueFail);
      if (r.queue[0]?.id !== queueId) fail('queue_gone');
      log.push(['queue.resume', queueId]);
      const [next, ...queue] = r.queue.map((q) => ({ ...q, pausedReason: undefined, resumable: false }));
      patch(r, { queue, ops: [{ op: 'upsert', message: userMessage(next.clientId, next.text, next.files || []) }] });
      reply(r);
      return {};
    },
    'prompt.answer': async ({ sessionId, promptId, optionIds = [], text, confirm, cancel }) => {
      const r = get(sessionId);
      await wait(300);
      log.push(['answer', promptId, optionIds, text || '', ...(confirm ? ['confirm'] : []), ...(cancel ? ['cancel'] : [])]);
      if (flags.answer === 'uncertain') return { status: 'uncertain' };
      if (flags.answer) fail(flags.answer);
      if (flags.promptMoved) { flags.promptMoved = false; patch(r, { prompt: clone(PROMPTS.edit) }); fail('prompt_changed'); }
      if (r.prompt?.id !== promptId) fail('prompt_changed');
      const chosen = r.prompt.options.filter((o) => optionIds.includes(o.id));
      if (r.prompt.body?.truncated && chosen.some((o) => o.role === 'allow' || o.risky)) fail('needs_full_body');
      if (chosen.some((o) => o.risky) && !confirm) fail('needs_confirm');
      if (cancel) { setTimeout(() => afterAnswer(r, false, '你取消了这个问题'), 200); return { status: 'answered' }; }
      if (promptId === 'p-q1') patch(r, { prompt: clone(PROMPTS.choice[1]) });
      else {
        const picked = r.prompt.options.find((o) => o.id === optionIds[0]);
        setTimeout(() => afterAnswer(r, picked ? picked.role !== 'deny' : false, picked ? '你拒绝了这一步' : `你让它换个做法：${text}`), 200);
      }
      return { status: 'answered' };
    },
    'session.compact': async ({ sessionId }) => {
      const r = get(sessionId);
      patch(r, { state: 'running', activity: { text: '正在压缩上下文', since: Date.now() } });
      setTimeout(() => patch(r, { state: 'idle', activity: null, controls: { ...r.controls, usage: { ...r.controls.usage, used: 14200 } } }), 1500);
      return { status: 'started' };
    },
    'complete.files': async ({ projectId, query }) => {
      await wait(60);
      if (flags.failComplete) { flags.failComplete = false; fail('unavailable'); }
      const root = projectOf(projectId).path;
      const at = query.lastIndexOf('/');
      const found = at >= 0 && at === query.length - 1 ? fs.list(`${root}/${query.slice(0, -1)}`) : query ? fs.search(root, query.slice(at + 1), 40, true) : fs.list(root);
      return { items: (found.entries || []).map((e) => { const path = e.path.slice(root.length + 1); return { path, name: e.name, kind: e.kind, insert: `@${/\s/.test(path) ? `"${path}"` : path}${e.kind === 'dir' ? '/' : ''}` }; }) };
    },
    'complete.slash': async () => { await wait(80); return { items: clone(COMMANDS) }; },
    'session.create': async ({ projectId, source, clientId, text, attachments, model, effort, mode, confirm }) => {
      log.push(['create', { model, effort, mode, confirm }]);
      await wait(400);
      if (flags.firstFail) { // 窗格开了，但第一句没送进去
        const { code, hidden } = flags.firstFail, from = records.get('t1').session;
        const lost = { ...clone(from), id: `tmp-${++serial}`, projectId, source, title: '新会话', state: 'idle', live: true, provisional: true };
        records.set(lost.id, { ...records.get('t1'), session: lost, messages: [], queue: [] });
        emitAgents();
        fail(code, hidden ? {} : { terminalSessionId: lost.id });
      }
      const id = `new${++serial}`;
      const r = { session: { id, projectId, source, title: text.slice(0, 24) || '新会话', updatedAt: Date.now(), live: true, state: 'running', provisional: true }, messages: [userMessage(clientId, text, attachments)], activity: { text: '正在启动', since: Date.now() }, suggestion: null, binding: `b-${id}`, seq: 0, queue: [], tasks: [], prompt: null, controls: controlsOf(source) };
      for (const [k, v] of Object.entries({ model, effort, mode })) if (v) r.controls[k].current = v;
      if (flags.effortUnread && r.controls.effort) delete r.controls.effort.current; // 还没回答过，读不到
      records.set(id, r);
      flags.empty = false;
      emitAgents();
      emit('history.changed', { projectId });
      if (!flags.unproven) setTimeout(() => reply(r), 300); // unproven：后台一直没对上记录
      return { session: clone(r.session), ...(flags.unproven ? { starting: true } : {}) };
    },

    'attachments.pick': () => new Promise((done) => {
      const input = Object.assign(document.createElement('input'), { type: 'file', multiple: true });
      input.onchange = () => done({ files: [...input.files].map((f) => addFile(f.name, f.type.startsWith('image/') ? URL.createObjectURL(f) : undefined)) });
      input.oncancel = () => done({ files: [] });
      input.click();
    }),
    'attachments.add': async ({ name, mime, data }) => { await wait(120); return { id: addFile(name, mime.startsWith('image/') ? `data:${mime};base64,${data}` : undefined).id }; },
    'attachments.discard': async ({ ids }) => { log.push(['discard', ids.length]); return {}; },

    'files.resolve': async ({ projectId, base, paths }) => { log.push(['resolve', paths.length]); await wait(20); return { entries: paths.map((p) => fs.resolve(projectOf(projectId).path, base, p)) }; },
    'files.read': ({ path }) => readFile(path),
    'files.list': async ({ path, projectId }) => { inRange('list', path, projectId); await wait(40); const r = fs.list(path); return r.error ? fail(r.error) : r; },
    'files.search': async ({ path, projectId, query, limit }) => { inRange('search', path, projectId); await wait(30); return fs.search(path, query, limit); },
    'files.watch': async ({ paths }) => { watched = paths; return {}; },
    'files.reveal': async ({ path }) => { log.push(['reveal', path]); note(`访达会显示：${path}`); return {}; },
    'files.openExternal': async ({ path }) => { log.push(['external', path]); note(`默认应用会打开：${path}`); return {}; },

    'terminal.attach': async ({ sessionId }) => {
      const r = get(sessionId);
      if (!r.session.live) fail('unsupported');
      attached = sessionId;
      return { mode: 'text', lines: terminalLines(r, projectOf(r.session.projectId), SOURCES) };
    },
    'terminal.update': async () => ({}),
    'terminal.detach': async () => { attached = null; return {}; },
  };
  let watched = [];
  let attached = null;
  const log = [];
  const addFile = (name, url) => { const id = `f${++serial}`; files.set(id, { url }); return { id, name, ...(url ? { url } : {}) }; };

  const demo = {
    drafts: kept,
    /** 整队暂停，说明原因。 */
    pause(id, reason) { const r = get(id); patch(r, { queue: r.queue.map((q, i) => ({ ...q, pausedReason: reason, resumable: i === 0 })) }); },
    ...review.demo, repos: review.repos, originals: originals.demo,
    log, flags, emit,
    /** 从访达拖进来的文件夹。 */ drag: side.drag,
    /** 模拟文件夹打不开：gone、denied、offline。 */ lose: side.lose,
    patch: (id, change) => patch(get(id), change), records,
    /** 在终端里按 Esc 打断。 */
    interrupt(id = shown) { const r = get(id); r.run = null; patch(r, { state: 'idle', activity: null, ops: [{ op: 'upsert', message: { id: `i${++serial}`, role: 'system', state: 'done', blocks: [{ type: 'interrupted' }] } }] }); },
    /** 在终端里按两下 Esc 回退：某条和它后面的都不在了。 */
    rewind(id, messageId) { const r = get(id); r.run = null; r.messages.splice(r.messages.findIndex((m) => m.id === messageId)); Object.assign(r, { binding: `b-${++serial}`, seq: 0, activity: null }); r.session.state = 'idle'; emitAgents(); emit('session.reset', { sessionId: id }); },
    /** 后台终于对上了正式记录。 */ prove(id) { flags.unproven = false; rename(get(id)); },
    get watched() { return watched; },
    get shown() { return shown; },
    open(id) { emit('app.command', { command: 'open-session', session: clone(get(id).session) }); },
    scene(name) {
      flags.hang = false;
      flags.empty = name === 'empty';
      if (name === 'chat') demo.open('s1');
      if (name === 'files') demo.open('g1');
      if (name === 'long') demo.open('f3');
      if (name === 'new') emit('app.command', { command: 'new', id: 'seat' });
      if (name === 'empty') { emit('history.changed', { projectId: 'sand' }); emit('app.command', { command: 'new', id: 'sand' }); }
      if (name === 'loading') { flags.hang = true; demo.open('r2'); }
      if (name === 'error') { flags.failRead.add('r3'); flags.failHistory.add('recipe'); emit('history.changed', { projectId: 'recipe' }); demo.open('r3'); }
    },
    /** 用户在终端里选了“允许”。 */
    allow() {
      const r = get('s1');
      if (r.session.state !== 'waiting') return;
      afterAnswer(r, true);
    },
    emit,
    /** 给当前会话换一个确认框。 */
    ask(kind, id = shown) {
      const r = get(id);
      patch(r, { state: 'waiting', activity: null, prompt: clone(kind === 'choice' ? PROMPTS.choice[0] : PROMPTS[kind]) });
    },
    /** agent 改了正在看的文件。 */
    editFile(path, change = (t) => `${t.startsWith('#') ? t.replace('\n\n', '\n\n（agent 刚刚加上的一段说明。）\n\n') : `# agent 刚刚加上的一行\n${t}`}`) {
      emit('file.changed', { path, rev: fs.write(path, change), state: 'changed' });
    },
    deleteFile(path) { fs.remove(path); emit('file.changed', { path, state: 'deleted' }); },
    editWatched() { const path = watched.find((p) => /\.(md|py|csv|html)$/.test(p)); if (path) demo.editFile(path); else note('先打开一个文字类文件'); },
  };
  const redraw = () => { if (attached) { const r = get(attached); emit('terminal.lines', { sessionId: attached, lines: terminalLines(r, projectOf(r.session.projectId), SOURCES) }); } };
  const note = mountDraftBar(demo);
  globalThis.demo = demo;

  demo.call = (method, params) => (HANDLERS[method] ? HANDLERS[method](clone(params)) : fail('unsupported'));
  return { call: demo.call };
}
