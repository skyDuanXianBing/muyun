// 向宿主确认文件是否存在。同一时刻的多次询问合成一批，结果按项目缓存。
import { call, on } from '../bridge/index.js';

const BATCH = 100;
const MISS_TTL = 15000; // agent 可能马上就会建出这个文件，所以“不存在”只记一小会儿
const cache = new Map();
const queue = new Map();
let timer = 0;

const keyOf = (scope, path) => `${scope.projectId}\n${scope.base || ''}\n${path}`;

/** @returns 已确认的结果；null 表示确认不存在；undefined 表示还不知道。 */
export function known(scope, path) {
  const hit = cache.get(keyOf(scope, path));
  if (!hit) return undefined;
  if (!hit.entry && Date.now() - hit.at > MISS_TTL) return undefined;
  return hit.entry;
}

export function resolve(scope, path) {
  const now = known(scope, path);
  if (now !== undefined) return Promise.resolve(now);
  const key = keyOf(scope, path);
  if (!queue.has(key)) {
    let done;
    const promise = new Promise((r) => { done = r; });
    queue.set(key, { scope, path, done, promise });
    timer ||= setTimeout(flush, 20);
  }
  return queue.get(key).promise;
}

async function flush() {
  timer = 0;
  const groups = new Map();
  for (const [key, job] of queue) {
    const id = `${job.scope.projectId}\n${job.scope.base || ''}`;
    if (!groups.has(id)) groups.set(id, []);
    groups.get(id).push([key, job]);
  }
  queue.clear();
  for (const jobs of groups.values()) {
    for (let i = 0; i < jobs.length; i += BATCH) {
      const part = jobs.slice(i, i + BATCH);
      const { projectId, base } = part[0][1].scope;
      call('files.resolve', { projectId, base, paths: part.map(([, j]) => j.path) })
        .then(({ entries }) => entries, () => null)
        .then((entries) => part.forEach(([key, job], k) => {
          const entry = entries?.[k] || null;
          if (entries) cache.set(key, { entry, at: Date.now() });
          job.done(entry);
        }));
    }
  }
  if (cache.size > 5000) for (const key of [...cache.keys()].slice(0, 2000)) cache.delete(key);
}

on('file.changed', ({ path, state }) => {
  for (const [key, hit] of cache) if (hit.entry?.path === path && state === 'deleted') cache.delete(key);
});
