// 结束会话，以及刚结束后的“重新打开”。
// 先问宿主现在的状态：没有后果的直接结束，有的说清后果再确认；然后带着那次的 ticket 提交。
// 期间有变化就重新取、再问一次。只有明确未启动的身份等待可以短暂复核。超时和失联不自动重来。
import { call } from './bridge/index.js';
import { flushDrafts, handBack } from './chat/draft-store.js';
import { Transcript } from './chat/transcript.js';
import { ask } from './dialog.js';
import { explain } from './errors.js';
import { toast } from './lib/dom.js';
import { announce } from './sidebar/notes.js';
import { store } from './store.js';

const STATE = { working: '它正在运行，结束会中断这一轮。', blocked: '它在等你确认，结束会中断这一轮。' };
const KEEP = '会停止它并关掉终端窗格，不删除会话记录。结束后左栏里还能找到它，接着聊。';
/** 毫秒。long：结果不明的说明要看得完；reopen：重新打开过了这么久还没好，就先说一声。 */
export const WAIT = { long: 8000, reopen: 5000 };
const SHOWN = 8; // 秒
const AGAIN = new Set(['still_exiting', 'unavailable', 'history_identity_pending', 'history_ambiguous',
  'history_stale', 'history_unavailable', 'resume_failed', 'history_launch_failed', 'busy', 'conflict',
  'blocked', 'unsupported_shell', 'cc101_launcher_unavailable', 'original_folder_missing', 'workspace_not_found', 'unsupported']);
const ending = new Set();

/** changed(id)：它结束了或重新打开了，正在看它的那一页要跟着变。archive：为了归档才结束，一定先问，结束后由那边说明。返回有没有结束。 */
export async function endSession(id, changed, { archive = false } = {}) {
  if (ending.has(id) || !store.session(id)?.live) return false;
  ending.add(id);
  try { return await end(id, changed, archive); } catch (err) { toast(explain(err, 'end'), err.code === 'timeout' ? WAIT.long : undefined); return false; } finally {
    ending.delete(id);
    if (store.session(id)?.ending) store.update({ id, ending: false });
  }
}

async function end(id, changed, archive) {
  const { title, state: seen } = store.session(id);
  const mark = (on) => { if (store.session(id)) store.update({ id, ending: on }); };
  if (!archive && seen !== 'running' && seen !== 'waiting') mark(true); // 多半不用再问，点下就有反应
  for (let again = false; ; again = true) {
    const { state, queued, draft, ticket } = await call('session.endInfo', { sessionId: id });
    const list = [STATE[state], queued > 0 && `还有 ${queued} 条排队的消息不会发出，文字会放回输入框。`, draft !== false && '终端输入框里可能还有没发出的字，结束后就没有了。'].filter(Boolean);
    if (archive || again || list.length) {
      mark(false);
      const words = archive ? { title: `“${title}”还在运行`, text: '归档前要先关闭它：停止它并关掉终端窗格，不删除会话记录。', action: '关闭并归档' } : { title: `结束“${title}”？`, text: KEEP, action: '结束会话' };
      if (!await ask({ ...words, text: `${again ? '刚才它有了变化，请再看一次。' : ''}${words.text}`, list, danger: true })) return false;
    }
    mark(true);
    // 宿主会把排队的文字接在存着的草稿后面，所以先把还没存的写完。
    await flushDrafts();
    const done = handBack(id);
    try {
      const { reopen, exiting } = await call('session.end', { sessionId: id, confirm: true, ticket }) || {};
      store.update({ id, live: false, ending: false });
      if (!archive && reopen === true && !exiting) store.rememberClosed(id);
      Transcript.ended(id);
      changed(id);
      if (!archive) tell(id, title, { queued, exiting, offer: reopen === true && !exiting }, changed);
      return true;
    } catch (err) {
      if (err.code !== 'conflict') throw err;
    } finally { done(); }
  }
}

const AGAIN_LABEL = '重新打开';

/** run 有值时带“重新打开”。 */
const say = (id, text, { run, ...rest } = {}) => announce(`end-${id}`, text, { action: run && { label: AGAIN_LABEL, run }, seconds: SHOWN, ...rest });

function tell(id, title, { queued, exiting, offer }, changed) {
  const back = queued > 0 ? `，${queued} 条排队的文字放回了输入框` : '';
  const text = `${exiting ? `“${title}”的窗格已经关掉，它还在退出` : `已结束“${title}”`}${back}${offer ? '' : '，可稍后从左栏历史里打开'}`;
  say(id, text, { run: offer && (() => reopen(id, title, changed)) });
}

// 只等正式会话出现在运行列表，不能把后台创建了终端当成聊天页已经就绪。
function waitForAgent(id) {
  if (store.live.includes(id)) return true;
  return new Promise((resolve) => {
    const done = (ok) => { off(); clearTimeout(timer); resolve(ok); };
    const off = store.onChange(() => { if (store.live.includes(id)) done(true); });
    const timer = setTimeout(() => done(false), 20000);
  });
}

async function reopen(id, title, changed) {
  const release = Transcript.holdReopen(id);
  say(id, `正在重新打开“${title}”`, { closable: false, seconds: 0 });
  const slow = setTimeout(() => say(id, `“${title}”还没打开好，好了会出现在“运行中”里`, { seconds: 0 }), WAIT.reopen);
  try {
    // 只有后台明确返回“还在核实、没有启动”才能继续等；每次都重新核验同窗票据。
    for (const delay of [250, 600, 1200, 0]) {
      try {
        await call('session.reopen', { sessionId: id });
        break;
      } catch (err) {
        if (!delay || err.code !== 'history_identity_pending') throw err;
        await new Promise((resolve) => setTimeout(resolve, delay));
      }
    }
    const live = await waitForAgent(id);
    release();
    await changed(id);
    if (live) say(id, `已重新打开“${title}”`, { seconds: 3 });
    else say(id, '终端已启动，还没核实会话。请先检查“运行中”的终端，不要重复打开。', { bad: true, seconds: 12 });
  } catch (err) {
    release();
    changed(id);
    const again = AGAIN.has(err.code);
    say(id, explain(err, 'reopen'), { bad: true, seconds: again ? 0 : 12, run: again && (() => reopen(id, title, changed)) });
  } finally { clearTimeout(slow); }
}
