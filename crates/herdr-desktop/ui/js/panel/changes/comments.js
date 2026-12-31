// 看改动时写下的意见。只记在本次运行里，按项目分开；拼成一段文字后放进输入框，由用户自己发。
const MAX_CODE = 160;
const books = new Map();
let serial = 0;

export function commentsOf(projectId) {
  if (!books.has(projectId)) books.set(projectId, []);
  return books.get(projectId);
}

/** 一条意见认准：哪个文件、哪一侧、第几行，以及那一行当时的内容。 */
export const comment = (entry, row, text) => ({ id: `c${++serial}`, path: entry.path, area: entry.area, old: row.kind === 'm', line: row.kind === 'm' ? row.a : row.b, code: row.text, text });

/** 文件暂存、取消暂存以后，意见跟着它走。 */
export function follow(list, files) {
  for (const c of list) {
    if (files.some((f) => f.path === c.path && f.area === c.area)) continue;
    const now = files.find((f) => f.path === c.path);
    if (now) c.area = now.area;
  }
}

/** 在新的差异里找到原来的那一行：先看行号，再找内容相同且离得最近的。找不到返回 -1。 */
export function locate(c, rows) {
  const lineOf = (r) => (c.old ? (r.kind === 'm' ? r.a : 0) : (r.kind === 'm' ? 0 : r.b));
  let best = -1, gap = Infinity;
  for (let i = 0; i < rows.length; i++) {
    const line = lineOf(rows[i]);
    if (!line || rows[i].text !== c.code) continue;
    const d = Math.abs(line - c.line);
    if (d < gap) { best = i; gap = d; }
  }
  return best;
}

export const lineName = (c) => (c.old ? `原第 ${c.line} 行（已删掉）` : `第 ${c.line} 行`);

export function compose(list, projectName) {
  const order = [...list].sort((a, b) => a.path.localeCompare(b.path) || a.line - b.line);
  const parts = order.map((c, i) => {
    const code = c.code.trim();
    return `${i + 1}. ${c.path} ${lineName(c)}${code ? `\n   > ${code.length > MAX_CODE ? `${code.slice(0, MAX_CODE)}…` : code}` : ''}\n   ${c.text.replace(/\n/g, '\n   ')}`;
  });
  return `看了“${projectName}”里还没提交的改动，请按下面的意见修改：\n\n${parts.join('\n\n')}`;
}
