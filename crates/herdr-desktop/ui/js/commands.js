// 全部命令和快捷键只在这里登记：按键分派、命令面板和快捷键表都从这份清单来。
import { sheet } from './dialog.js';
import { esc, icon } from './lib/dom.js';
import { cap, item, openMenu, rule } from './menu.js';
import { store } from './store.js';

// combo 用 e.key 的小写写法；keys 是显示用的。没有 combo 的只出现在命令面板里。
export const COMMANDS = [
  { id: 'new', group: '会话', name: '新会话', icon: 'new', combo: 'n', keys: '⌘N' },
  { id: 'rename-session', group: '会话', name: '重命名会话', icon: 'edit' },
  { id: 'find', group: '会话', name: '在聊天里查找', icon: 'search', combo: 'f', keys: '⌘F' },
  { id: 'stop', group: '会话', name: '停止', icon: 'stop', combo: '.', keys: '⌘.' },
  { id: 'end-session', group: '会话', name: '结束会话', icon: 'x' },
  { id: 'attach', group: '会话', name: '添加附件', icon: 'clip', combo: 'u', keys: '⌘U' },
  { id: 'terminal', group: '会话', name: '看终端', icon: 'term' },
  { id: 'chat', group: '会话', name: '回到聊天', icon: 'read' },
  { id: 'session-window', group: '会话', name: '在单独窗口打开', icon: 'window', combo: 'shift+o', keys: '⇧⌘O' },
  { id: 'add-folder', group: '项目', name: '添加文件夹', icon: 'folder-add', combo: 'o', keys: '⌘O' },
  { id: 'new-project', group: '项目', name: '新建项目', icon: 'plus' },
  { id: 'clone-project', group: '项目', name: '从 Git 克隆', icon: 'fetch' },
  { id: 'new-tag', group: '项目', name: '新建分组', icon: 'dot' },
  { id: 'back', group: '切换', name: '后退', icon: 'undo', combo: '[', keys: '⌘[' },
  { id: 'forward', group: '切换', name: '前进', icon: 'steer', combo: ']', keys: '⌘]' },
  { id: 'previous-session', group: '切换', name: '上一个会话', icon: 'up', combo: 'alt+arrowup', keys: '⌥⌘↑' },
  { id: 'next-session', group: '切换', name: '下一个会话', icon: 'down', combo: 'alt+arrowdown', keys: '⌥⌘↓' },
  { id: 'search', group: '查找', name: '搜索会话和项目', icon: 'search', combo: 'k', keys: '⌘K' },
  { id: 'open-file', group: '查找', name: '在项目里找文件', icon: 'folder-open', combo: 'p', keys: '⌘P' },
  { id: 'changes', group: '查找', name: '看没提交的改动', icon: 'diff', combo: 'shift+g', keys: '⇧⌘G' },
  { id: 'web-preview', group: '查找', name: '预览本机网页', icon: 'web', combo: 'shift+l', keys: '⇧⌘L' },
  { id: 'palette', group: '查找', name: '命令面板', combo: 'shift+p', keys: '⇧⌘P' },
  { id: 'toggle-sidebar', group: '窗口', name: '收起或展开侧栏', icon: 'side', combo: 'b', keys: '⌘B' },
  { id: 'toggle-panel', group: '窗口', name: '打开或收起右侧面板', icon: 'panel' },
  { id: 'pin-window', group: '窗口', name: '窗口保持在最前或取消', icon: 'pin' },
  { id: 'detail', group: '窗口', name: '工具过程换一种详略', icon: 'sliders' },
  { id: 'settings', group: '窗口', name: '设置', icon: 'gear', combo: ',', keys: '⌘,' },
  { id: 'shortcuts', group: '窗口', name: '快捷键', icon: 'key', combo: '/', keys: '⌘/' },
];
const BY_COMBO = new Map(COMMANDS.filter((c) => c.combo).map((c) => [c.combo, c.id]));
// 中文输入法下标点键给出的字符可能不同，按键位认。
const CODE = { Period: '.', Comma: ',', Slash: '/', BracketLeft: '[', BracketRight: ']' };

export function commandOf(e) {
  if (!e.metaKey || e.ctrlKey) return null;
  return BY_COMBO.get(`${e.altKey ? 'alt+' : ''}${e.shiftKey ? 'shift+' : ''}${CODE[e.code] || e.key.toLowerCase()}`) || null;
}

/** usable(id) 说明这条命令现在能不能用；用不了的不列出来。 */
export function openPalette(usable) {
  let group;
  const commands = COMMANDS.filter((c) => c.id !== 'palette' && usable(c.id)).map((c) => {
    const head = c.group === group ? '' : (group ? rule : '') + cap(c.group);
    group = c.group;
    return head + item({ run: 'command', id: c.id, lead: icon(c.icon), label: c.name, keys: c.keys });
  }).join('');
  const projects = store.capabilities.create ? store.projects.map((p) => item({ run: 'side-new', id: p.id, lead: icon('folder'), label: `在“${p.name}”新建会话` })).join('') : '';
  const width = Math.min(520, innerWidth - 32);
  openMenu(document.activeElement || document.body, commands + (projects ? rule + cap('新会话') + projects : ''), {
    at: { x: (innerWidth - width) / 2, y: Math.min(110, innerHeight / 8) }, search: '输入要做的事', label: '命令面板', wide: true,
  });
}

const typing = (k) => [
  ['发送', k.send], ['换行', k.line], ['运行中改用另一种发送方式', k.other], ['取回上一条', '↑'], ['接受下一句建议', '⇥'], ['引用文件', '@'], ['命令和技能', '/'],
  ['选确认卡片里的第几项', '1–9'],
];

const SIDE = [['上下移动', '↑ ↓'], ['选几个', '⌘ 或 ⇧ 加点击'], ['连着选', '⇧↑ ⇧↓'], ['这一行的更多操作', '→'], ['保存新名字', '↩'], ['放弃改名或拖动', 'esc']];

/** offered(id) 说明这台机器上有没有这条命令；keys 是现在的发送键。 */
export function showShortcuts(offered, keys) {
  const table = (title, rows) => `<h3>${esc(title)}</h3><dl>${rows.map(([name, keys]) => `<div><dt>${esc(name)}</dt><dd><kbd>${esc(keys)}</kbd></dd></div>`).join('')}</dl>`;
  const names = [...new Set(COMMANDS.map((c) => c.group))];
  const parts = names.map((g) => table(g, COMMANDS.filter((c) => c.group === g && c.keys && offered(c.id)).map((c) => [c.name, c.keys])));
  sheet({ title: '快捷键', html: `<div class="keys"><div>${parts.join('')}</div><div>${table('输入框', typing(keys))}${table('左栏', SIDE)}</div></div>` });
}
