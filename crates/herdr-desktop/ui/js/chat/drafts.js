// 每个会话各存一份草稿：文字、附件，以及从命令列表里选的命令。只管数据，不碰 DOM。
const drafts = new Map();
const NEW = 'new\n';
/** 新会话页每个项目各有一份。 */
export const newKey = (projectId) => `${NEW}${projectId}`;
/** 修改以前的消息时另用一份，不动正在写的。 */
export const editKey = (id) => `${id}\nedit`;
const isEdit = (key) => key.endsWith('\nedit');
/** 这份草稿归哪个会话或项目；修改以前的消息用的那份不长期保存，没有归属。 */
export const addressOf = (key) => (isEdit(key) ? null : key.startsWith(NEW) ? { projectId: key.slice(NEW.length) } : { sessionId: key });
const blank = () => ({ text: '', files: [] }); // unsure：{at, images, after?}，上次发送没得到确认；用户一改字就不算了

/** 谁要跟着草稿的变动做事（现在只有本机保存）。 */
let watcher = { changed() {}, taken() {}, renamed() {} };
export const watchDrafts = (w) => { watcher = w; };
export const draftChanged = (key) => watcher.changed(key);

export const draftOf = (key) => {
  if (!drafts.has(key)) drafts.set(key, blank());
  return drafts.get(key);
};
export function writeDraft(key, text) { const d = draftOf(key); if (d.text !== text) delete d.unsure; d.text = text; draftChanged(key); }
/** 拿走去发送：结果出来以前，存着的那份先不删。 */
export const takeDraft = (key) => { const d = draftOf(key); drafts.delete(key); watcher.taken(key, d); return d; };

/** 送不出去时把内容放回草稿，排在用户后来又写的内容前面。 */
export function putBack(key, draft) {
  const now = draftOf(key);
  // 和别的内容接在一起就不再是那一条了
  if (!now.text && !now.files.length) now.unsure = draft.unsure; else delete now.unsure;
  now.text = [draft.text, now.text].filter(Boolean).join('\n');
  now.files.unshift(...draft.files);
  now.command ||= draft.command;
  draftChanged(key);
}

export function restoreIfEmpty(key, draft) {
  const current = draftOf(key);
  if (current.text || current.files.length) return false;
  drafts.set(key, draft);
  draftChanged(key);
  return true;
}

/** 没发成的退回来：正写着别的就接在后面，不打断。返回是不是只有它自己。 */
export function giveBack(key, draft) {
  if (restoreIfEmpty(key, draft)) return true;
  const now = draftOf(key);
  delete now.unsure;
  now.text = [now.text, draft.text].filter(Boolean).join('\n');
  now.files.push(...draft.files);
  draftChanged(key);
  return false;
}

/** 新会话页换了项目：写着的带过去；那边已经有草稿就各留各的。 */
export function carryDraft(from, to) {
  const draft = draftOf(from);
  if (from === to || (!draft.text && !draft.files.length) || !restoreIfEmpty(to, draft)) return;
  drafts.delete(from);
  draftChanged(from);
}

/** 会话换了编号：草稿跟过去，已有的也不丢。 */
export function renameDraft(from, to) {
  watcher.renamed(from, to);
  move(from, to);
  move(editKey(from), editKey(to));
}
function move(from, to) {
  const old = drafts.get(from);
  drafts.delete(from);
  if (old && (old.text || old.files.length)) putBack(to, old);
}
