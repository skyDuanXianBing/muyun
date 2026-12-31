// 演示宿主里分组、项目、会话的增删：约定见 ../bridge.md〔4〕。没有真的硬盘，文件夹都是编出来的。
const HOME = '/Users/demo';
const base = (path) => path.split('/').pop();

export function manageHandlers({ projects, palette, made, records, get, emit, emitAgents, changed, drop, touch, step, confirmed, fail, wait, flags, log }) {
  const removed = []; // 最近移走的：{undoId, project, before, at}
  const jobs = new Map();
  const scans = new Set();
  const full = new Set([`${HOME}/work/old-site`]); // 已经有东西的位置
  let serial = 0, last = [];

  const folder = (path) => {
    const there = projects.find((p) => p.path === path);
    return { path, name: base(path), ...(there ? { projectId: there.id } : {}), git: path !== `${HOME}/code` };
  };
  function insert(path, tagId, name = base(path), git = true) {
    const p = { id: `n${++serial}`, tagId: tagId || 'none', name, path, git };
    projects.push(p);
    return p.id;
  }
  function addOne(path, tagId) {
    const there = projects.find((p) => p.path === path);
    if (there) return { path, projectId: there.id, existed: true };
    if (path.includes('/locked')) return { path, code: 'denied' };
    if (path.startsWith('/Volumes/')) return { path, code: 'offline' };
    return { path, projectId: insert(path, tagId, base(path), folder(path).git) };
  }
  const tag = (id) => made.find((t) => t.id === id) || fail('not_found');
  const checkName = (name) => { if (!name.trim() || /[/:]/.test(name) || name.startsWith('.')) fail('name_invalid'); };

  function putBack(entries) {
    const items = entries.map(({ project, before }) => {
      const there = projects.find((p) => p.path === project.path);
      if (there) return { path: project.path, projectId: there.id };
      const at = projects.findIndex((p) => p.id === before);
      if (!made.some((t) => t.id === project.tagId)) project.tagId = 'none';
      projects.splice(at < 0 ? projects.length : at, 0, project);
      return { path: project.path, projectId: project.id };
    });
    for (const e of entries) removed.splice(removed.indexOf(e), 1);
    changed();
    return { items };
  }

  async function runClone(job) {
    const say = (more) => { Object.assign(job.state, more); emit('clone.state', { ...job.state }); };
    say({ state: 'running', phase: '接收文件', percent: 0 });
    for (let n = 1; n <= 8; n++) {
      await wait(flags.slowClone || 90);
      if (job.stopped) { say({ state: 'cancelled' }); return; }
      say({ percent: n * 12.5, ...(n > 6 ? { phase: '整理文件' } : {}) });
      if (n === 3 && flags.failClone) { const code = flags.failClone; flags.failClone = null; say({ state: 'failed', code }); jobs.delete(job.state.jobId); return; }
    }
    const projectId = insert(job.path, job.tagId);
    changed();
    say({ state: 'done', projectId });
    jobs.delete(job.state.jobId);
  }

  return {
    capabilities: { tagManage: true, projectAdd: true, folderDrop: true, folderScan: true, projectCreate: true, projectClone: true, projectRemove: true, projectBatch: true, sessionHide: true, sessionBatch: true, historyFilter: true },
    drag(paths) { last = paths; },
    handlers: {
      'tag.create': async ({ tagId, name }) => {
        await step('tag-create', { tagId, name });
        if (made.some((t) => t.id === tagId)) fail(made.length >= palette.length ? 'tags_full' : 'conflict');
        made.push({ ...palette.find((t) => t.id === tagId), name });
        changed();
        return {};
      },
      'tag.delete': async ({ tagId, confirm }) => {
        await step('tag-delete', { tagId, confirm });
        confirmed(confirm);
        made.splice(made.indexOf(tag(tagId)), 1);
        for (const p of projects) if (p.tagId === tagId) p.tagId = 'none';
        changed();
        return {};
      },
      'tag.recolor': async ({ tagId, to }) => {
        await step('tag-recolor', { tagId, to });
        const old = tag(tagId);
        if (made.some((t) => t.id === to)) fail('conflict');
        made[made.indexOf(old)] = { ...palette.find((t) => t.id === to), name: old.name };
        for (const p of projects) if (p.tagId === tagId) p.tagId = to;
        changed();
        return {};
      },
      'tag.move': async ({ tagId, before }) => {
        await step('tag-move', { tagId, before });
        const [t] = made.splice(made.indexOf(tag(tagId)), 1);
        made.splice(before === null ? made.length : made.findIndex((x) => x.id === before), 0, t);
        changed();
        return {};
      },

      'folder.pick': async ({ purpose, start }) => {
        log('pick', { purpose, start });
        await wait(60);
        const next = flags.pick;
        flags.pick = null;
        return { folders: (next || [{ add: `${HOME}/work/reading-list`, parent: `${HOME}/code` }[purpose]]).map(folder) };
      },
      'folder.dropped': async () => { log('dropped', {}); const paths = last; last = []; return { folders: paths.map(folder) }; },
      'folder.home': async () => ({ path: `${HOME}/work` }),
      'folder.scan': async ({ path, scanId }) => {
        log('scan', { path });
        scans.add(scanId);
        const names = path === `${HOME}/code` ? ['blog', 'tools/clock', 'tools/notes'] : [];
        for (let t = 0; t < (flags.slowScan || 60) && scans.has(scanId); t += 30) await wait(30);
        const stopped = !scans.delete(scanId);
        return { items: names.slice(0, stopped ? 1 : 99).map((n) => folder(`${path}/${n}`)), ...(stopped || flags.manyInside ? { truncated: true } : {}) };
      },
      'folder.scanStop': async ({ scanId }) => { log('scan-stop', {}); scans.delete(scanId); return {}; },

      'project.add': async ({ paths, tagId }) => { await step('add', { paths, tagId }); const items = paths.map((p) => addOne(p, tagId)); changed(); return { items }; },
      'project.create': async ({ name, parent, git, tagId }) => {
        await step('create-project', { name, parent, git, tagId });
        checkName(name);
        const path = `${parent}/${name}`;
        if (full.has(path) || projects.some((p) => p.path === path)) fail('target_exists');
        const projectId = insert(path, tagId, name, Boolean(git));
        changed();
        return { projectId };
      },
      'clone.start': async ({ url, name, parent, tagId }) => {
        await step('clone', { url, name, parent, tagId });
        if (!/^(https?:\/\/|ssh:\/\/|git@)[^\s]+$/.test(url)) fail('url_invalid');
        checkName(name);
        const path = `${parent}/${name}`;
        if (full.has(path) || projects.some((p) => p.path === path)) fail('target_exists');
        const job = { path, tagId, state: { jobId: `c${++serial}`, name, state: 'running' } };
        jobs.set(job.state.jobId, job);
        runClone(job);
        return { jobId: job.state.jobId };
      },
      'clone.cancel': async ({ jobId }) => { log('clone-cancel', { jobId }); const job = jobs.get(jobId); if (job) job.stopped = true; jobs.delete(jobId); return {}; },
      'project.remove': async ({ projectIds, confirm }) => {
        await step('remove', { projectIds, confirm });
        confirmed(confirm);
        const undoId = `u${++serial}`, at = Date.now();
        // 倒着记，放回去时后面的先就位。
        const entries = projects.map((p, i) => ({ undoId, project: p, before: projects[i + 1]?.id, at })).filter((e) => projectIds.includes(e.project.id)).reverse();
        removed.unshift(...entries);
        drop(projectIds);
        return { undoId };
      },
      'project.restore': async ({ undoId, path }) => {
        await step('restore', { undoId, path });
        const entries = removed.filter((e) => (undoId ? e.undoId === undoId : e.project.path === path));
        if (!entries.length) fail('undo_gone');
        return putBack(entries);
      },
      'project.removed': async ({ limit }) => { await wait(60); return { items: removed.slice(0, limit).map((e) => ({ path: e.project.path, name: e.project.name, removedAt: e.at })) }; },
      'project.forget': async ({ path }) => { const at = removed.findIndex((e) => e.project.path === path); if (at >= 0) removed.splice(at, 1); return {}; },
      'project.moveMany': async (change) => {
        await step('move-many', change);
        const { projectIds, tagId, before } = change;
        if (tagId !== undefined && before !== undefined) fail('unsupported');
        const list = projects.filter((p) => projectIds.includes(p.id));
        if (tagId !== undefined) for (const p of list) p.tagId = tagId || 'none';
        if (before !== undefined) {
          for (const p of list) projects.splice(projects.indexOf(p), 1);
          projects.splice(before === null ? projects.length : projects.findIndex((p) => p.id === before), 0, ...list);
        }
        changed();
        return {};
      },

      'session.markMany': async ({ sessionIds, ...marks }) => {
        await step('mark-many', { sessionIds, ...marks });
        const failed = [];
        for (const id of sessionIds) {
          const r = get(id);
          if (marks.hidden && r.session.live) { failed.push({ sessionId: id, code: 'unsupported' }); continue; }
          Object.assign(r.session, marks);
          touch(r);
        }
        return failed.length ? { failed } : {};
      },
      'history.hidden': async ({ cursor, limit }) => {
        await wait(60);
        const all = [...records.values()].map((r) => ({ ...r.session })).filter((s) => s.hidden);
        const from = Number(cursor) || 0;
        return { items: all.slice(from, from + limit), ...(from + limit < all.length ? { next: String(from + limit) } : {}) };
      },
    },
  };
}

/** 会话是不是符合左栏的筛选。 */
export function fits(session, filter) {
  if (!filter) return true;
  const { sources, states } = filter;
  return (!sources || sources.includes(session.source)) && (!states || states.includes(session.live ? session.state : 'ended'));
}
