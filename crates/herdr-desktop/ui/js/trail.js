// 看过的会话和新会话页，供“后退 / 前进”使用。只在本次运行里记着。
const MAX = 50;
const list = [];
let at = -1;
const same = (a, b) => a && a.session === b.session && a.project === b.project;

export function visit(entry) {
  if (same(list[at], entry)) { list[at] = entry; return; }
  list.splice(at + 1);
  list.push(entry);
  if (list.length > MAX) list.shift();
  at = list.length - 1;
}

/** 往前或往后走一步，跳过已经不在的；走不动时返回 null，位置不变。 */
export function step(by, alive, move = true) {
  for (let i = at + by; i >= 0 && i < list.length; i += by) {
    if (!alive(list[i]) || same(list[at], list[i])) continue;
    if (move) at = i;
    return list[i];
  }
  return null;
}

export function renameVisit(from, to) { for (const e of list) if (e.session === from) e.session = to; }
