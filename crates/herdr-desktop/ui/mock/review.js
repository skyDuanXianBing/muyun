// 演示宿主里 C 批的动作：看改动、消息操作、通知、单独窗口、网页预览。全部在内存里，照 bridge.md 的格式回话。
const clone = (v) => JSON.parse(JSON.stringify(v));

const services = `@@ -28,14 +28,16 @@ def ensure_open(room: Room, day) -> None:


 def create_booking(user, seat: Seat, slot_start):
     ensure_open(seat.room, slot_start.date())
-    taken = Booking.objects.filter(seat=seat, slot_start=slot_start, status="active").exists()
-    if taken:
-        raise SeatTaken(seat)
-    return Booking.objects.create(user=user, seat=seat, slot_start=slot_start, status="active")
+    try:
+        with transaction.atomic():
+            return Booking.objects.create(
+                user=user, seat=seat, slot_start=slot_start, status="active"
+            )
+    except IntegrityError as err:
+        raise SeatTaken(seat) from err


 def cancel_booking(booking: Booking) -> None:
     booking.status = "cancelled"
@@ -61,6 +63,7 @@ def report_slot_1(room: Room, day):
     """第 1 个时段的入座情况。"""
     start = timezone.make_aware(day) + timedelta(hours=8)
     taken = Booking.objects.filter(seat__room=room, slot_start=start, status="active")
+    # 上限改成可以按阅览室设置
     return {"start": start.isoformat(), "taken": taken.count(), "limit": settings.ROOM_LIMIT}
`.replace(/^(?=\n)/gm, ' '); // 差异里的空行带一个前导空格
const added = (lines) => `@@ -0,0 +1,${lines.length} @@\n${lines.map((l) => `+${l}`).join('\n')}\n`;
/** 1 万行：每 20 行里有几行增删，和真实的大改动差不多。 */
function huge() {
  const out = [];
  let a = 1, b = 1;
  for (let part = 0; out.length < 10000; part++) {
    out.push(`@@ -${a},14 +${b},16 @@ 第 ${part + 1} 组座位`);
    for (let i = 0; i < 12; i++) { out.push(` {"seat": "A${part}-${i}", "room": "三楼 静音区", "open": true, "hours": [8, 9, 10, 11, 12, 13, 14]},`); }
    for (let i = 0; i < 2; i++) out.push(`-{"seat": "B${part}-${i}", "limit": 4},`);
    for (let i = 0; i < 4; i++) out.push(`+{"seat": "B${part}-${i}", "limit": 6, "note": "考试周延长"},`);
    a += 60; b += 62;
  }
  return `${out.join('\n')}\n`;
}

const SEAT = '/Users/demo/work/seat-booking';
const file = (path, area, status, diff, extra = {}) => ({ path, area, status, diff, file: status === 'deleted' ? undefined : `${SEAT}/${path}`, n: 1, ...extra });
const start = () => ({
  seat: { branch: 'fix/double-booking', files: [
    file('booking/templates/room.html', 'conflict', 'modified', '@@ -8,3 +8,8 @@\n <h1>{{ room.name }}</h1>\n+<<<<<<< HEAD\n <p>可约 3 天</p>\n+=======\n+<p>可约 7 天</p>\n+>>>>>>> main\n <ul>\n'),
    file('booking/services.py', 'unstaged', 'modified', services),
    file('booking/legacy.py', 'unstaged', 'deleted', '@@ -1,4 +0,0 @@\n-# 旧的写法，已经不用了\n-def book(seat):\n-    seat.taken = True\n-    seat.save()\n'),
    file('data/seats.json', 'unstaged', 'modified', huge),
    file('static/logo.png', 'unstaged', 'modified', null, { binary: true, size: 48213 }),
    file('data/dump.sql', 'unstaged', 'modified', { too_large: 8388608 }),
    file('docs/预约流程.md', 'untracked', 'added', added(['# 预约流程', '', '从选座到签到的完整过程。'])),
    file('notes/<img src=x onerror=pwned=31>.txt', 'untracked', 'added', added(['<script>pwned=32</script>', '文件名和内容都按文字显示。'])),
    file('booking/migrations/0014_uniq_active_seat_slot.py', 'staged', 'added', added(['class Migration(migrations.Migration):', '    dependencies = [("booking", "0013_room")]'])),
    file('booking/services.py', 'staged', 'modified', '@@ -1,5 +1,6 @@\n """座位预约的写入入口。"""\n from datetime import timedelta\n \n+from django.conf import settings\n from django.db import transaction\n from django.utils import timezone\n'),
    file('docs/errors.md', 'staged', 'renamed', '', { from: 'docs/error-codes.md' }),
  ] },
  shift: { branch: 'main', files: [{ path: 'README.md', area: 'unstaged', status: 'modified', diff: '@@ -1 +1,2 @@\n # 门店排班\n+每周一早上自动生成。\n', n: 1 }] },
});

export function reviewHandlers({ records, get, emit, emitAgents, fail, wait, flags, log, note, patch, reply, userMessage, restart, projects }) {
  const repos = start();
  const repo = (id) => { if (id === 'sand') fail('not_repo'); return repos[id] ||= { branch: 'main', files: [] }; };
  const revOf = (f) => `${f.n}`;
  const textOf = (f) => (typeof f.diff === 'function' ? f.diff = f.diff() : f.diff);
  const count = (f, sign) => (typeof textOf(f) === 'string' ? f.diff.split('\n').filter((l) => l[0] === sign).length : undefined);
  const show = (f) => ({ path: f.path, ...(f.file ? { file: f.file } : {}), ...(f.from ? { from: f.from } : {}), area: f.area, status: f.status, ...(f.binary ? { binary: true, size: f.size } : f.diff?.too_large ? { size: f.diff.too_large } : { added: count(f, '+'), removed: count(f, '-') }), rev: revOf(f) });
  const at = (r, item) => r.files.find((f) => f.path === item.path && f.area === item.area);
  const changed = (projectId) => { if (watching === projectId) emit('changes.changed', { projectId }); };
  let watching = null;
  let serial = 0;

  /** 先核对全部版本，再动手；故意失败的文件放进 failed。 */
  async function change(kind, { projectId, items, confirm }, each) {
    log(kind, { projectId, paths: items.map((x) => x.path), ...(confirm === undefined ? {} : { confirm }) });
    await wait(120);
    if (flags.changeError) { const code = flags.changeError; flags.changeError = null; fail(code); }
    if (kind === 'revert' && confirm !== true) fail('needs_confirm');
    const r = repo(projectId);
    const list = items.map((x) => { const f = at(r, x); if (!f || revOf(f) !== x.rev) fail('changes_stale'); return f; });
    const bad = flags.failPath;
    flags.failPath = null;
    for (const f of list) if (f.path !== bad) each(r, f);
    changed(projectId);
    return bad ? { failed: [{ path: bad, code: 'denied' }] } : {};
  }
  function move(r, f, area) {
    const there = r.files.find((x) => x !== f && x.path === f.path && x.area === area);
    if (there) { r.files.splice(r.files.indexOf(there), 1); if (typeof there.diff === 'string' && typeof textOf(f) === 'string') f.diff = there.diff + f.diff; }
    f.area = area;
    f.n++;
  }

  let notify = { permission: 'undecided', done: false, waiting: false, title: false, badge: false };

  /* 网页视图：真的宿主会用另一个原生视图，这里在同样的位置盖一块假网页。 */
  let web = null;
  const LOCAL = ['localhost', '127.0.0.1', '[::1]'];
  const allowed = (text) => { try { const u = new URL(text); return /^https?:$/.test(u.protocol) && !u.username && !u.password && LOCAL.includes(u.hostname) ? u : null; } catch { return null; } };
  const state = (extra) => emit('web.state', { url: web.list[web.at], title: '预约系统（开发中）', loading: false, canBack: web.at > 0, canForward: web.at < web.list.length - 1, ...extra });
  function place({ rect, visible }) {
    if (!web) return;
    if (rect) Object.assign(web.el.style, { left: `${rect.x}px`, top: `${rect.y}px`, width: `${rect.width}px`, height: `${rect.height}px` });
    if (visible !== undefined) web.el.hidden = !visible;
  }
  async function load() {
    const { el } = web;
    const url = web.list[web.at];
    const mine = web.ticket = Symbol('load');
    state({ loading: true, title: undefined });
    await wait(url.includes('slow') ? 1500 : 150);
    if (web?.ticket !== mine) return;
    const { port, pathname } = new URL(url);
    el.replaceChildren(Object.assign(document.createElement('h1'), { textContent: '阅览室座位' }), Object.assign(document.createElement('p'), { textContent: `${pathname}　这是演示用的假网页，由宿主盖在这个位置上。` }));
    if (port === '9999') state({ error: 'refused', title: undefined });
    else if (port === '8443') state({ error: 'certificate', title: undefined });
    else state();
  }

  const step = async () => { await wait(200); if (flags.actError) { const code = flags.actError; flags.actError = null; fail(code); } };
  function cut(sessionId, messageId, point) {
    const r = get(sessionId);
    if (['running', 'waiting'].includes(r.session.state)) fail('agent_working');
    const i = r.messages.findIndex((m) => m.id === messageId && m.point === point);
    if (i < 0) fail('point_gone');
    return { r, i };
  }

  return {
    capabilities: { changes: true, changesStage: true, changesRevert: true, notifications: true, badge: true, autoUnread: true, archivedAll: true, sessionWindow: true, windowPin: true, webPreview: true },
    repos,
    handlers: {
      'changes.list': async ({ projectId }) => {
        await wait(flags.slowChanges || 60);
        if (flags.failChanges) { flags.failChanges = false; fail('unavailable'); }
        const r = repo(projectId);
        return { rev: String(++serial), branch: r.branch, files: r.files.map(show), total: r.files.length, ...(flags.outside ? { outsideTotal: flags.outside } : {}) };
      },
      'changes.diff': async ({ projectId, path, area, rev }) => {
        await wait(40);
        const f = at(repo(projectId), { path, area }) || fail('not_found');
        if (flags.moving) { flags.moving--; f.n++; }
        if (revOf(f) !== rev) fail('changes_stale');
        if (f.binary) return { rev, binary: true };
        if (f.diff?.too_large) fail('too_large', { size: f.diff.too_large });
        return { rev, diff: textOf(f) };
      },
      'changes.watch': async ({ projectId }) => { watching = projectId; log('watch', projectId); return {}; },
      'changes.stage': (p) => change('stage', p, (r, f) => move(r, f, 'staged')),
      'changes.unstage': (p) => change('unstage', p, (r, f) => move(r, f, f.status === 'added' ? 'untracked' : 'unstaged')),
      'changes.revert': (p) => change('revert', p, (r, f) => r.files.splice(r.files.indexOf(f), 1)),

      'message.edit': async ({ sessionId, messageId, point, clientId, text, attachments, confirm }) => {
        log('edit', { messageId, text, confirm, attachments: attachments.length });
        await step();
        if (confirm !== true) fail('needs_confirm');
        const { r, i } = cut(sessionId, messageId, point);
        r.messages.splice(i, r.messages.length, userMessage(clientId, text, attachments));
        restart(r);
        reply(r);
        return { status: 'written' };
      },
      'message.regenerate': async ({ sessionId, messageId, point, confirm }) => {
        log('regenerate', { messageId, confirm });
        await step();
        if (confirm !== true) fail('needs_confirm');
        const { r, i } = cut(sessionId, messageId, point);
        r.messages.splice(r.messages.slice(0, i).findLastIndex((m) => m.role === 'user') + 1);
        restart(r);
        reply(r);
        return { status: 'written' };
      },
      'message.fork': async ({ sessionId, messageId, point }) => {
        log('fork', { messageId });
        await step();
        const { r, i } = cut(sessionId, messageId, point);
        const id = `fork${++serial}`;
        const session = { ...clone(r.session), id, title: `${r.session.title}（分支）`, updatedAt: Date.now(), live: true, state: 'idle' };
        records.set(id, { ...r, session, messages: clone(r.messages.slice(0, i + 1)), binding: `b-${id}`, seq: 0, queue: [], tasks: [], activity: null, controls: clone(r.controls) });
        emitAgents();
        emit('history.changed', { projectId: session.projectId });
        return { session: clone(session) };
      },

      'notify.get': async () => { await wait(60); if (flags.failNotify) { flags.failNotify = false; fail('unavailable'); } return clone(notify); },
      'notify.set': async (change) => {
        log('notify', change);
        await wait(120);
        notify = { ...notify, ...change };
        if ((change.done || change.waiting) && notify.permission === 'undecided') notify.permission = flags.denyNotify ? 'denied' : 'granted';
        return clone(notify);
      },
      'notify.openSettings': async () => { log('notifySettings'); note('会打开系统设置里的通知页'); return {}; },

      'history.archived': async ({ cursor, limit }) => {
        await wait(60);
        const all = [...records.values()].map((r) => r.session).filter((s) => s.archived).sort((a, b) => b.updatedAt - a.updatedAt);
        const from = Number(cursor) || 0;
        return { items: clone(all.slice(from, from + limit)), total: all.length, ...(from + limit < all.length ? { next: String(from + limit) } : {}) };
      },
      'session.window': async ({ sessionId }) => { get(sessionId); log('window', sessionId); note('会在单独的窗口里打开'); return {}; },
      'window.pin': async ({ on }) => { log('pin', on); note(on ? '窗口会保持在最前' : '窗口不再保持在最前'); return { pinned: on }; },

      'web.open': async ({ url, rect }) => {
        log('web', url);
        if (!allowed(url)) fail('url_not_allowed');
        if (!web) { web = { list: [], at: -1, el: Object.assign(document.createElement('div'), { className: 'mock-web', hidden: true }) }; document.body.append(web.el); }
        web.list.splice(web.at + 1);
        web.at = web.list.push(url) - 1;
        place({ rect });
        load();
        return {};
      },
      'web.update': async (change) => { log('webUpdate', change); place(change); return {}; },
      'web.go': async ({ action }) => {
        log('webGo', action);
        if (action === 'back' && web.at > 0) web.at--;
        if (action === 'forward' && web.at < web.list.length - 1) web.at++;
        if (action === 'stop') { web.ticket = null; state(); } else load();
        return {};
      },
      'web.close': async () => { log('webClose'); web?.el.remove(); web = null; return {}; },
    },
    demo: {
      /** agent 又改了一个文件。 */
      touch(projectId = 'seat', path = 'booking/services.py', area = 'unstaged', diff) { const f = at(repo(projectId), { path, area }); f.n++; if (diff) f.diff = diff(textOf(f)); emit('changes.changed', { projectId }); },
      /** 网页自己想跳到别的网站。 */
      webDone() { state({}); },
      webAway(url = 'https://example.com/login') { state({ error: 'blocked', blocked: url }); },
      tasks(id, tasks) {
        const now = Date.now();
        patch(get(id), { tasks: tasks || [
          { id: 't1', kind: 'command', title: 'python manage.py runserver', state: 'running', since: now - 754000, note: '监听 localhost:8000' },
          { id: 't2', kind: 'agent', title: '核对各阅览室的开放时间', state: 'running', since: now - 48000, note: '正在读 docs/预约流程.md', sessionId: 's4' },
          { id: 't3', kind: 'command', title: 'npm run build', state: 'failed', since: now - 90000, endedAt: now - 71000, note: '退出码 1' },
        ] });
      },
      quota(id) {
        const d = new Date();
        patch(get(id), { controls: { ...get(id).controls, quota: [{ id: 'week', label: '本周额度', percent: 62, resetsAt: new Date(d.getFullYear(), d.getMonth(), d.getDate() + 3, 9).getTime() }, { id: 'cost', label: '这个会话', value: '$1.20' }] } });
      },
    },
  };
}
