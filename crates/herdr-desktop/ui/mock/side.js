// 演示宿主里左栏的动作：改名、移动、工作树、标记。改完照约定发事件，页面自己不动列表。
import { controlsOf } from './agents.js';
import { manageHandlers } from './manage.js';

const clone = (v) => JSON.parse(JSON.stringify(v));
const EXTRA = [
  ['green', '绿色', '#3f9a5b', '#6cc487'], ['purple', '紫色', '#8a5bd0', '#b18be8'], ['red', '红色', '#cf4a43', '#ef8079'], ['yellow', '黄色', '#b58a13', '#e2bd4e'], ['teal', '青绿', '#1f8f87', '#53c4bb'],
  ['cyan', '天蓝', '#2a93b8', '#5fc0e0'], ['indigo', '靛蓝', '#5661cc', '#8d97f2'], ['lime', '黄绿', '#739421', '#a8c95a'], ['brown', '棕色', '#96683c', '#c99a6d'], ['rose', '玫红', '#c43d63', '#ec7d9b'],
].map(([id, name, color, colorDark]) => ({ id, name, color, colorDark }));

export function sideHandlers({ projects, tags, records, get, emit, emitAgents, fail, wait, flags, log, note, patch, drafts }) {
  const tickets = new Map();
  const closed = new Set();
  const palette = [...tags.filter((t) => t.id !== 'none'), ...EXTRA];
  const plain = tags.find((t) => t.id === 'none');
  const made = tags.filter((t) => t !== plain); // 建好的分组，先后就是显示的先后
  const names = Object.fromEntries([...palette, ...projects].map((x) => [x.id, x.name]));
  const first = new Map(); // 会话原来的标题
  const onDisk = [{ path: '/Users/demo/work/seat-booking-hotfix', branch: 'hotfix/calendar' }];
  let serial = 0;
  for (const p of projects) p.git = p.id !== 'sand';

  const usedAt = (id) => Math.max(0, ...[...records.values()].filter((r) => r.session.projectId === id).map((r) => r.session.updatedAt));
  const tree = () => clone({ tags: [...made, ...(projects.some((p) => p.tagId === 'none') ? [plain] : [])], palette, projects: projects.map((p) => ({ ...p, usedAt: usedAt(p.id) })) });
  const changed = () => emit('tree.changed', tree());
  const project = (id) => projects.find((p) => p.id === id) || fail('not_found');
  const step = async (name, data) => { log(name, data); await wait(80); if (flags.sideError) { const err = flags.sideError; flags.sideError = null; fail(err.code || err, err.code ? err : undefined); } };
  const confirmed = (yes) => { if (yes !== true) fail('needs_confirm'); };
  function drop(ids) {
    for (const r of records.values()) if (ids.includes(r.session.projectId) && r.session.live) { r.session.live = false; delete r.session.state; }
    for (const id of ids) projects.splice(projects.findIndex((p) => p.id === id), 1);
    changed();
    emitAgents();
  }
  function addTree(from, path, branch) {
    const p = { id: `wt${++serial}`, tagId: from.tagId, name: branch || path.split('/').pop(), path, git: true, worktreeOf: from.id };
    projects.splice(projects.indexOf(from) + 1, 0, p);
    changed();
    return { projectId: p.id };
  }
  const touch = (r) => { patch(r, {}); emitAgents(); emit('history.changed', { projectId: r.session.projectId }); };

  const manage = manageHandlers({ projects, palette, made, records, get, emit, emitAgents, changed, drop, touch, step, confirmed, fail, wait, flags, log });

  return {
    tree,
    drag: manage.drag,
    lose(id, how) { project(id).missing = how; changed(); },
    capabilities: { ...manage.capabilities, moveProject: true, projectOrder: true, projectRename: true, projectClose: true, projectTab: true, openIn: ['vscode', 'finder'], worktrees: true, tagRename: true, sessionMarks: true, sessionRename: true, sessionRef: true, sessionEnd: true },
    handlers: {
      ...manage.handlers,
      'project.move': async (change) => {
        await step('move', change);
        const { projectId, tagId, before } = change;
        const p = project(projectId);
        if (tagId !== undefined) p.tagId = tagId || 'none';
        if (tagId && !made.some((t) => t.id === tagId)) made.push(palette.find((t) => t.id === tagId));
        if (before !== undefined) {
          projects.splice(projects.indexOf(p), 1);
          projects.splice(before === null ? projects.length : projects.findIndex((x) => x.id === before), 0, p);
        }
        changed();
        return {};
      },
      'project.rename': async ({ projectId, name }) => { await step('rename', { projectId, name }); project(projectId).name = name || names[projectId]; changed(); return {}; },
      'project.close': async ({ projectId, confirm, group }) => {
        await step('close', { projectId, confirm, group });
        confirmed(confirm);
        project(projectId);
        drop([projectId, ...(group ? projects.filter((p) => p.worktreeOf === projectId).map((p) => p.id) : [])]);
        return {};
      },
      'project.newTab': async ({ projectId }) => { await step('tab', { projectId }); return {}; },
      'project.openIn': async ({ projectId, app }) => { await step('openIn', { projectId, app }); note(app === 'vscode' ? '会用 VS Code 打开' : '访达会显示'); return {}; },
      'worktree.list': async ({ projectId }) => {
        await wait(250);
        if (flags.failWorktrees) { flags.failWorktrees = false; fail('unavailable'); }
        const p = project(projectId);
        const open = projects.filter((x) => x.worktreeOf === projectId).map((x) => ({ path: x.path, branch: x.name, projectId: x.id }));
        return { items: [{ path: p.path, branch: 'main', projectId }, ...open, ...(projectId === 'seat' ? onDisk.filter((w) => !open.some((o) => o.path === w.path)) : [])] };
      },
      'worktree.create': async ({ projectId, branch }) => { await step('wt-create', { projectId, branch }); const p = project(projectId); return addTree(p, `${p.path}-${branch.replace(/\W+/g, '-')}`, branch); },
      'worktree.open': async ({ projectId, path }) => {
        await step('wt-open', { projectId, path });
        const there = projects.find((p) => p.path === path);
        return there ? { projectId: there.id } : addTree(project(projectId), path, onDisk.find((w) => w.path === path)?.branch);
      },
      'worktree.remove': async ({ projectId, confirm, force }) => {
        await step('wt-remove', { projectId, confirm, force });
        confirmed(confirm);
        if (!force && flags.dirty) fail('worktree_dirty', { changed: flags.dirty });
        drop([projectId]);
        return {};
      },
      'tag.rename': async ({ tagId, name }) => { await step('tag', { tagId, name }); (made.find((t) => t.id === tagId) || fail('not_found')).name = name || names[tagId]; changed(); return {}; },
      'session.rename': async ({ sessionId, title }) => {
        await step('title', { sessionId, title });
        const r = get(sessionId);
        if (!first.has(sessionId)) first.set(sessionId, r.session.title);
        r.session.title = title || first.get(sessionId);
        r.session.renamed = Boolean(title);
        touch(r);
        return { scope: 'local' };
      },
      'session.mark': async ({ sessionId, ...marks }) => { await step('mark', { sessionId, ...marks }); const r = get(sessionId); if (marks.hidden && r.session.live) fail('unsupported'); Object.assign(r.session, marks); touch(r); return {}; },
      'session.ref': async ({ sessionId }) => { await wait(30); const r = get(sessionId); return { path: project(r.session.projectId).path, nativeId: `demo-${sessionId}` }; },
      'session.endInfo': async ({ sessionId }) => {
        await wait(40);
        const r = get(sessionId);
        const ticket = `tk${++serial}`;
        tickets.set(ticket, { sessionId, queue: JSON.stringify(r.queue) });
        return { state: { running: 'working', waiting: 'blocked' }[r.session.state] || 'idle', queued: r.queue.length, draft: Boolean(flags.termDraft), ticket };
      },
      'session.end': async ({ sessionId, confirm, ticket }) => {
        log('end', { sessionId, confirm });
        confirmed(confirm);
        const r = get(sessionId);
        const seen = tickets.get(ticket);
        tickets.delete(ticket);
        if (seen?.sessionId !== sessionId) fail('conflict');
        // 先把排队的文字接到草稿后面，没结束成再拿掉。
        const was = drafts.get(sessionId)?.text || '';
        const save = (text) => { if (text) drafts.set(sessionId, { text }); else drafts.delete(sessionId); emit('draft.changed', { sessionId, text }); };
        if (r.queue.length) save([was, ...r.queue.map((q) => q.text)].filter(Boolean).join('\n\n'));
        await wait(flags.endLag || 60);
        const code = flags.endError || (JSON.stringify(r.queue) === seen.queue ? '' : 'conflict');
        flags.endError = null;
        if (code) { if (code !== 'timeout' && r.queue.length) save(was); fail(code); }
        r.run = null;
        r.queue = [];
        r.session.live = false;
        delete r.session.state;
        touch(r);
        closed.add(sessionId);
        return { ok: true, reopen: true, ...flags.endReply };
      },
      // 只能用于刚结束的会话，一次有效。
      'session.reopen': async ({ sessionId }) => {
        log('reopen', sessionId);
        await wait(flags.reopenLag || 150);
        if (flags.reopenError) { const code = flags.reopenError; flags.reopenError = null; fail(code); }
        if (!closed.delete(sessionId)) fail('not_found');
        const r = get(sessionId);
        Object.assign(r.session, { live: true, state: 'idle' });
        r.controls = controlsOf(r.session.source);
        touch(r);
        return { ok: true };
      },
    },
  };
}
