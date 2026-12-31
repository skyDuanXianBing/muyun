// 发送键：回车，或 ⌘ 回车。另一种发送方式（排队或插话）多按一个键。
import { store } from '../store.js';

const byMod = () => store.prefs.sendKey === 'mod';
export const sendKeys = () => (byMod() ? { send: '⌘↩', other: '⇧⌘↩', line: '↩' } : { send: '↩', other: '⌘↩', line: '⇧↩' });

/** 按下的是不是发送：'send'、'other' 或 null。组字时的回车由调用方先排除。 */
export function wantsSend(e) {
  if (e.key !== 'Enter' || e.altKey) return null;
  if (byMod()) return e.metaKey || e.ctrlKey ? (e.shiftKey ? 'other' : 'send') : null;
  if (e.shiftKey) return null;
  return e.metaKey ? 'other' : 'send';
}
