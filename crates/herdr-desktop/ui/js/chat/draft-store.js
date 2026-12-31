// 草稿跨重启：什么时候读、写、删。文件、权限和过期由宿主管；正文不写偏好，也不进日志。
import { call, on, send } from '../bridge/index.js';
import { store } from '../store.js';
import { addressOf, draftOf, giveBack, watchDrafts } from './drafts.js';

/** 毫秒。停止输入多久后写；读不到时最多等多久。 */
export const PAUSE = { write: 1000, read: 300 };
const MAX_BYTES = 64 * 1024;

const loads = new Map(); // 每份草稿每次运行只读一次
const saved = new Map(); // 本机存着的那份：{text, files, unsure?}
const doubts = new Map(); // 上次发送没得到确认的：先核对对话，再决定放不放回输入框
const held = new Map(); // 正在发、还没有结果的
const timers = new Map();
const writes = new Map(); // 同一份的写入排好先后
const dropped = new Map(); // 恢复时没能带回来的图片数

const usable = (key) => Boolean(store.capabilities.drafts && addressOf(key));
const blank = (key) => { const d = draftOf(key); return !d.text && !d.files.length; };

/** 读回上次没发出去的文字。这期间已经写了新的，就以新写的为准。 */
export function loadDraft(key) {
  if (!usable(key)) return Promise.resolve();
  if (!loads.has(key)) loads.set(key, read(key));
  return loads.get(key);
}
async function read(key) {
  try {
    const { draft } = await call('draft.get', addressOf(key));
    if (saved.has(key)) return;
    saved.set(key, { text: draft?.text || '', files: draft?.files || 0, unsure: draft?.unsure });
    if (draft?.text && draft.unsure) { doubts.set(key, draft); return; }
    if (!draft?.text || !blank(key) || held.has(key)) return;
    draftOf(key).text = draft.text;
    if (draft.files > 0) dropped.set(key, draft.files);
  } catch { loads.delete(key); }
}
/** 换地方以前等一下，宿主不回话也不卡住。 */
export const loadSoon = (key) => Promise.race([loadDraft(key), new Promise((ok) => { setTimeout(ok, PAUSE.read); })]);

/**
 * 上次不确定的那条。look 收到它的文字和标记，返回真表示已经在对话里：删掉存着的，什么都不放回。
 * 其余放回输入框，标记留着，下次重开还会再核对。返回要说的话，没有就是空的。
 */
export async function settleDoubt(key, look, where) {
  const draft = doubts.get(key);
  if (!draft) return '';
  const found = await look({ ...draft.unsure, text: draft.text });
  if (found === undefined || doubts.get(key) !== draft) return ''; // 页面换走了，下次再核对
  doubts.delete(key);
  const { text, files } = draft;
  if (found) {
    if (saved.get(key)?.text === text) write(key, blank(key) ? { text: '', files: [] } : draftOf(key));
    return '';
  }
  const back = { text, files: [], unsure: draft.unsure };
  if (blank(key)) Object.assign(draftOf(key), back); else giveBack(key, back);
  const lost = files > 0 ? `${files} 张图片没有保留，要重新添加。` : '';
  return `这条上次未确认是否发出，发送前请先看一眼${where}。${lost}`;
}

/** 恢复时要说的话，只说一次。 */
export function lostNote(key) {
  const n = dropped.get(key);
  dropped.delete(key);
  return n ? `上次没发出的文字还在，${n} 张图片没有保留，要重新添加。` : '';
}

const mark = (u) => (u ? { at: u.at, images: u.images, ...(u.after ? { after: u.after } : {}) } : undefined);
function write(key, { text, files, unsure }) {
  clearTimeout(timers.get(key));
  timers.delete(key);
  const now = { text: text.trim() ? text : '', files: text.trim() ? files.length : 0, unsure: text.trim() ? mark(unsure) : undefined };
  const was = saved.get(key);
  if (was ? was.text === now.text && was.files === now.files && was.unsure?.at === now.unsure?.at : !now.text && !loads.has(key)) return;
  if (new TextEncoder().encode(now.text).length > MAX_BYTES) return; // 这么长也发不出去，留着上一次存的
  saved.set(key, now);
  const next = (writes.get(key) || Promise.resolve())
    .then(() => call('draft.set', { ...addressOf(key), text: now.text, ...(now.files ? { files: now.files } : {}), ...(now.unsure ? { unsure: now.unsure } : {}) }))
    .catch(() => { if (saved.get(key) === now) saved.delete(key); }) // 没存上，下次改动再写
    .finally(() => { if (writes.get(key) === next) writes.delete(key); });
  writes.set(key, next);
}

function later(key) {
  clearTimeout(timers.get(key));
  timers.set(key, setTimeout(() => write(key, draftOf(key)), PAUSE.write));
}

/** 发出去了（或已经进了排队）：删掉存着的，期间新写的照存。 */
export function settleDraft(key) { if (held.delete(key)) write(key, draftOf(key)); }

/** 不确定有没有发出去：先留着，等看到正式记录再删。 */
export function keepUnsure(key) { if (held.has(key) && blank(key)) write(key, held.get(key)); }

/** 把还没写的都写完。正在发、还没有结果的也按“不确定”存一份，这时退出就不会当成没发过。 */
export function flushDrafts() {
  for (const [key, draft] of held) if (draft.sent && blank(key)) write(key, { ...draft, unsure: draft.sent });
  for (const key of [...timers.keys()]) write(key, draftOf(key));
  return Promise.all(writes.values());
}

watchDrafts({
  changed(key) {
    if (!usable(key)) return;
    held.delete(key);
    dropped.delete(key);
    if (doubts.has(key)) return; // 还在核对上次那条，先不盖掉它
    if (draftOf(key).text.trim()) later(key); else write(key, draftOf(key));
  },
  taken(key, draft) {
    if (!usable(key)) return;
    clearTimeout(timers.get(key));
    timers.delete(key);
    held.set(key, draft);
  },
  // 存着的那份由宿主一起改名，这里只搬记着的状态。
  renamed(from, to) {
    for (const map of [loads, saved, held, dropped, doubts]) {
      if (map.has(from) && !map.has(to)) map.set(to, map.get(from));
      map.delete(from);
    }
    if (!timers.has(from)) return;
    clearTimeout(timers.get(from));
    timers.delete(from);
    later(to);
  },
});

/** 正在结束的会话：宿主会把排队的文字接到草稿后面，没结束成再拿掉。 */
const handing = new Set();
/** 开始接收；返回的函数在有结果以后调用。 */
export function handBack(key) {
  handing.add(key);
  return () => handing.delete(key);
}
/** 存着的那份从 was 变成 now，同样的变动用到正在写的文字上，用户新写的和图片都留着。 */
function follow(text, was, now) {
  if (text.startsWith(was)) return now + text.slice(was.length);
  if (now.startsWith(was)) return text + now.slice(was.length);
  const tail = was.startsWith(now) ? was.slice(now.length) : '';
  return tail ? text.replace(tail, () => '') : text;
}

const synced = new Set();
/** 别的窗口改了同一份草稿，这里也跟着变了。 */
export const onDraftSynced = (fn) => synced.add(fn);
on('draft.changed', ({ sessionId, projectId, text }) => {
  const key = sessionId || (projectId && `new\n${projectId}`);
  const was = saved.get(key);
  if (!was) return; // 这里还没读过，用到时再读
  const draft = draftOf(key);
  if (handing.has(key)) {
    saved.set(key, { text, files: was.files });
    const next = follow(draft.text, was.text, text);
    if (next === draft.text) return;
    draft.text = next;
    if (next !== text) later(key);
    synced.forEach((fn) => fn(key));
    return;
  }
  saved.set(key, { text, files: 0 });
  if (held.has(key) || timers.has(key) || draft.files.length || draft.text !== was.text) return; // 这边有自己写的，不动
  draft.text = text;
  synced.forEach((fn) => fn(key));
});
on('app.closing', async () => { await flushDrafts(); send('app.closeReady'); });
addEventListener('pagehide', flushDrafts);
document.addEventListener('visibilitychange', () => { if (document.hidden) flushDrafts(); });
