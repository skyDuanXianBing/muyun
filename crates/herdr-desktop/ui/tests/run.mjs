// 页面的自动检查：用本机 Chrome 打开 demo.html，走一遍真实操作。
// 用法：node tests/run.mjs [名字片段]      需要 playwright-core（见 README.md）
import assert from 'node:assert/strict';
import { execFileSync, execSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chatCases } from './chat.mjs';
import { attachmentCases } from './attachments.mjs';
import { manageCases } from './manage.mjs';
import { originalCases } from './originals.mjs';
import { draftCases } from './drafts.mjs';
import { queueCases } from './queue.mjs';
import { reviewCases } from './review.mjs';
import { sideCases } from './side.mjs';

const ui = join(dirname(fileURLToPath(import.meta.url)), '..');
const require = createRequire(import.meta.url);
function playwright() {
  try { return require('playwright-core'); } catch { return require(join(execSync('npm root -g').toString().trim(), '@playwright/cli/node_modules/playwright-core')); }
}
const shots = process.env.SHOTS;
if (shots) mkdirSync(shots, { recursive: true });
const only = process.argv[2]?.split('|'); // 几个片段用 | 隔开；以 ! 开头表示不跑
const cases = [];
const test = (name, fn, options = {}) => cases.push({ name, fn, options });
const SEAT = '/Users/demo/work/seat-booking';

/* ---------- 会话 ---------- */
// Drive the real native bridge with controllable completion order. No sleeps:
// navigation must win even when restoration resolves after a complete edit.
function delayedHost() {
  const row = (id) => ({ id, title: id, source: 'pi', projectId: 'p', live: true, state: 'idle', updatedAt: 1 });
  const pending = (id) => ({ ...row(id), source: 'cc101', provisional: true, state: 'waiting' });
  const gate = (name) => new Promise((resolve) => { window[name] = resolve; });
  const log = window.actions = [];
  const init = gate('releaseInit');
  window.webkit = { messageHandlers: { host: { async postMessage({ method, params }) {
    const ok = (result) => ({ ok: true, result });
    log.push([method, params.sessionId || null]);
    if (method === 'app.init') {
      await init;
      return ok({ prefs: { lastSession: 'previous' }, sources: [{ id: 'pi', name: 'Pi' }],
        tags: [{ id: 'tag', name: '测试', color: '#778899' }], projects: [{ id: 'p', name: '测试', tagId: 'tag', path: '/tmp' }],
        agents: [row('current'), row('slow'), pending('blocker'), pending('second')], capabilities: { create: true, submit: true } });
    }
    if (method === 'session.open') {
      const id = params.sessionId;
      if (id === 'previous' && params.limit === 1) await gate('releaseRestore');
      if (id === 'slow') await gate('releaseSlow');
      if (id === 'unknown') return { ok: false, error: { code: window.empty ? 'first_message' : 'record_unmatched' } };
      if (id === 'previous' && params.limit !== 1) {
        if (window.delayHistory) await gate('finishRead');
        if (window.failHistory) return { ok: false, error: { code: 'unavailable' } };
      }
      const session = id === 'previous' ? { ...row(id), source: 'cc101', live: false } : row(id);
      return ok({ session, binding: 'binding-' + id, seq: 0, messages: [] });
    }
    if (method === 'session.create') {
      await gate('releaseCreate');
      return ok({ session: { ...row('temporary'), provisional: true }, starting: true });
    }
    if (method === 'session.send' && window.delaySend) await gate('finishSend');
    if (method === 'session.send') return window.refusal ? { ok: false, error: window.refusal } : ok({ status: 'written' });
    if (method === 'terminal.attach') return ok({ mode: 'native' });
    if (method === 'terminal.update' && params.rect) (window.rects ||= []).push([params.rect.width, params.deferResize]);
    if (method === 'history.list') return ok({ items: [] });
    return ok({});
  } } } };
}

const settle = (page, gate) => page.evaluate(async (name) => {
  window[name]();
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}, gate);

test('拖动分界：失焦、取消和切走都提交终端最终尺寸', async ({ page }) => {
  await page.evaluate(() => releaseInit());
  await page.waitForFunction(() => !!window.releaseRestore);
  await settle(page, 'releaseRestore');
  await page.click('#agents [data-id=current][data-do=open]');
  await page.click('#bar [data-id=term]');
  await page.locator('#term.native').waitFor();
  for (const mode of ['blur', 'pointercancel', 'leave']) {
    const box = await page.locator('#sideGrip').boundingBox();
    await page.mouse.move(box.x + 3, box.y + 100);
    await page.mouse.down();
    await page.mouse.move(box.x + 35, box.y + 100, { steps: 4 });
    await page.waitForFunction(() => window.rects?.at(-1)?.[1] === true);
    const width = await page.evaluate((why) => {
      const current = document.querySelector('#term').getBoundingClientRect().width;
      if (why === 'blur') window.dispatchEvent(new Event('blur'));
      if (why === 'pointercancel') document.querySelector('#sideGrip').dispatchEvent(new PointerEvent('pointercancel', { pointerId: 1 }));
      if (why === 'leave') document.querySelector('#bar [data-id=chat]').click();
      return current;
    }, mode);
    await page.waitForFunction(() => !document.querySelector('#win.dragging') && window.rects.at(-1)[1] === false);
    assert.equal(await page.evaluate(() => window.rects.at(-1)[0]), width);
    await page.mouse.up();
  }
}, { navigation: true });

test('恢复冲突：单个和多个候选只跳首个终端，不带走草稿', async ({ page }) => {
  await page.evaluate(() => releaseInit());
  await page.waitForFunction(() => !!window.releaseRestore);
  await settle(page, 'releaseRestore');
  await page.fill('#input', '留在原会话');
  for (const count of [1, 2]) {
    await page.evaluate((candidateCount) => {
      window.refusal = { code: 'history_identity_pending', candidateCount, terminalSessionId: 'blocker' };
    }, count);
    await page.click('#send');
    await page.getByText(count === 1 ? '有个 cc101 会话还在等确认，先处理它再继续' : '有 2 个 cc101 会话还在等确认，先处理第一个再继续').waitFor();
    assert.equal(await page.inputValue('#input'), '留在原会话');
    await page.click('#dockNote [data-do=conflict-terminal]');
    await page.locator('#term.native').waitFor();
    assert.equal(await page.getAttribute('.agent[aria-current]', 'data-id'), 'blocker');
    await page.evaluate(() => hostReceive([{ event: 'app.command', data: { command: 'open-session', id: 'previous' } }]));
    await page.locator('#input:enabled').waitFor();
    assert.equal(await page.inputValue('#input'), '留在原会话');
  }
  assert.deepEqual(await page.evaluate(() => actions.filter(([k]) => k === 'terminal.attach')), [['terminal.attach','blocker'],['terminal.attach','blocker']]);
}, { navigation: true });

test('恢复冲突：缺失、已关闭或歧义不跳，其他失败按原因保留草稿', async ({ page }) => {
  await page.evaluate(() => releaseInit());
  await page.waitForFunction(() => !!window.releaseRestore);
  await settle(page, 'releaseRestore');
  await page.fill('#input', '不能丢失');
  const pending = { code: 'history_identity_pending' };
  const send = async (error) => {
    await page.evaluate((e) => { window.refusal = e; }, error);
    await page.click('#send');
    await page.locator('#dockNote [role=alert]').waitFor();
    assert.equal(await page.inputValue('#input'), '不能丢失');
  };
  await send({ ...pending, terminalSessionId: 'blocker', candidateCount: 2 });
  await page.locator('[data-do=conflict-terminal]').waitFor();
  await page.evaluate(() => hostReceive([{ event: 'agents.changed', data: { agents: [] } }]));
  for (const [error, part] of [
    [pending, '还在等确认'], [{ ...pending, terminalSessionId: 'blocker' }, '还在等确认'],
    [{ code: 'history_ambiguous' }, '多条记录'], [{ code: 'history_stale' }, '已变化'],
    [{ code: 'workspace_not_found' }, '项目已经关闭'], [{ code: 'resume_timeout' }, '还没确认'],
    [{ code: 'resume_failed' }, '没能恢复'], [{ code: 'still_exiting' }, '还在退出'],
  ]) {
    assert.equal(await page.locator('#dockNote [data-do=conflict-terminal]').count(), 0);
    await send(error);
    assert.ok((await page.innerText('#dockNote')).includes(part));
    assert.equal(await page.locator('#dockNote [data-do=conflict-terminal]').count(), 0);
  }
  assert.equal(await page.evaluate(() => actions.some(([k]) => k === 'terminal.attach')), false);
}, { navigation: true });

test('导航竞态：恢复迟到不抢新会话，创建迟到和改名不抢其他会话', async ({ page }) => {
  await page.evaluate(() => releaseInit());
  await page.waitForFunction(() => !!window.releaseRestore);
  await page.click('#newBtn');
  await page.fill('#input', '新建目标');
  await settle(page, 'releaseRestore');
  assert.equal(await page.locator('.start #input').count(), 1);
  assert.equal(await page.inputValue('#input'), '新建目标');
  await page.click('#send');
  await page.waitForFunction(() => !!window.releaseCreate);
  await page.click('.agent[data-id=current]');
  await page.fill('#input', '当前目标');
  await settle(page, 'releaseCreate');
  await page.evaluate(() => hostReceive([{ event: 'session.renamed', data: { from: 'temporary', session: { id: 'formal', projectId: 'p', source: 'pi', title: '已创建', live: true } } }]));
  assert.equal(await page.inputValue('#input'), '当前目标');
  assert.equal(await page.getAttribute('.agent[aria-current]', 'data-id'), 'current');
  await page.click('#send');
  assert.deepEqual(await page.evaluate(() => actions.filter(([k]) => ['session.send','session.create'].includes(k))), [['session.create',null],['session.send','current']]);
}, { navigation: true });

test('导航竞态：慢打开与启动恢复均不能覆盖菜单选中目标', async ({ page }) => {
  await page.evaluate(() => releaseInit());
  await page.waitForFunction(() => !!window.releaseRestore);
  await page.click('.agent[data-id=slow]');
  await page.waitForFunction(() => !!window.releaseSlow);
  await page.evaluate(() => hostReceive([{ event: 'app.command', data: { command: 'open-session', id: 'current' } }]));
  await page.fill('#input', '当前会话草稿');
  await settle(page, 'releaseSlow');
  await settle(page, 'releaseRestore');
  assert.equal(await page.getAttribute('.agent[aria-current]', 'data-id'), 'current');
  assert.equal(await page.inputValue('#input'), '当前会话草稿');
}, { navigation: true });

test('导航竞态：初始化前的最后一次导航优先于启动恢复', async ({ page }) => {
  await page.click('#newBtn');
  await settle(page, 'releaseInit');
  await page.locator('.start #input:enabled').waitFor();
  assert.equal(await page.evaluate(() => actions.some(([k]) => k === 'session.open')), false);
}, { navigation: true });

test('侧栏：分组、项目、展开更多、搜索、菜单', async ({ page }) => {
  const rows = page.locator('#tree .sess[data-do=open]');
  await rows.nth(4).waitFor();
  assert.equal(await rows.count(), 5);
  await page.click('.more-row');
  await page.waitForFunction(() => document.querySelectorAll('#tree .sess[data-do=open]').length === 9);
  await page.click('.more-row');
  assert.equal(await rows.count(), 5);
  await page.fill('#q', '潮位');
  await page.waitForFunction(() => document.querySelectorAll('#tree .proj').length === 1);
  await page.fill('#q', '不存在的东西');
  await page.getByText('没有匹配的分组、项目或会话').waitFor();
  await page.press('#q', 'Escape');
  await rows.nth(4).waitFor();
  await page.hover('[data-proj=seat]');
  await page.click('[data-key=o-seat]');
  const menu = await page.innerText('#pop');
  assert.match(menu, /打开文件夹[\s\S]*重命名[\s\S]*分组[\s\S]*复制项目路径[\s\S]*从左栏移走/);
  await page.keyboard.press('Escape');
  assert.equal(await page.evaluate(() => document.activeElement.dataset.key), 'o-seat');
  assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('.sess .src')).position), 'static');
});

test('发送、流式更新只动最后一条、停止', async ({ page }) => {
  await page.click('[data-id=t1].agent');
  await ready(page, '缺测的时段');
  await page.evaluate(() => {
    window.touched = new Set();
    new MutationObserver((list) => list.forEach((m) => { const row = m.target.parentElement?.closest?.('.msg') || m.target.closest?.('.msg'); if (row) window.touched.add(row.dataset.id); })).observe(document.querySelector('#rows'), { subtree: true, childList: true, characterData: true });
  });
  // 回复要慢到来得及点停止，否则机器忙时会先写完。
  await page.evaluate(() => { demo.flags.replyStep = 400; });
  await page.fill('#input', '第一行');
  await page.press('#input', 'Shift+Enter');
  await page.type('#input', '第二行');
  await page.press('#input', 'Enter');
  assert.equal(await page.inputValue('#input'), '');
  await page.locator('.msg.user', { hasText: '第二行' }).waitFor();
  await page.locator('.msg .md', { hasText: '好的，我按' }).waitFor();
  await page.click('#stop');
  await page.getByText('已停止').waitFor();
  await page.locator('#send').waitFor();
  assert.equal(await page.locator('.msg.user', { hasText: '第二行' }).count(), 1, '临时消息被真实记录替换，不重复');
  const touched = await page.evaluate(() => [...window.touched]);
  assert.ok(!touched.includes('t1-0') && !touched.includes('t1-1'), `旧消息被改动：${touched}`);
});

test('未知 Codex 身份：只重读、保留终端入口，空线程提示可撤销', async ({ page }) => {
  await page.evaluate(() => releaseInit());
  await page.waitForFunction(() => !!window.releaseRestore);
  const publish = (empty) => page.evaluate((b) => {
    window.empty = b;
    const row = { id: 'unknown', live: true, provisional: true, source: 'codex', projectId: 'p', title: 'Codex', state: 'idle', ...(b ? { firstPrompt: true } : {}) };
    hostReceive([{ event: 'agents.changed', data: { agents: [row] } }]);
  }, empty);
  await page.evaluate(async () => { (await import('app/js/chat/transcript.js')).WAIT.prove = 300; });
  await publish(false);
  await page.click('#agents .agent[data-id=unknown]');
  await page.getByText('正在核对这个会话的记录').waitFor();
  await page.getByText('无法核实这个会话的记录').waitFor();
  await page.click('.err [data-do=retry]');
  await page.getByText('正在核对这个会话的记录').waitFor();
  await page.getByText('无法核实这个会话的记录').waitFor();
  await publish(true);
  await page.getByText('第一句请在终端里发，之后就能在这里聊').waitFor();
  await publish(false);
  await page.getByText('无法核实这个会话的记录').waitFor();
  await page.click('.err [data-id=term]');
  await page.locator('#term.native').waitFor();
  assert.equal(await page.evaluate(() => actions.filter(([k]) => k === 'session.send').length), 0);
}, { navigation: true });

test('历史核对：首帧可输入，慢读说明、取消、连按一次、恢复中转终端', async ({ page }) => {
  await page.evaluate(() => { window.delayHistory = true; releaseInit(); });
  await page.waitForFunction(() => !!window.releaseRestore);
  await settle(page, 'releaseRestore');
  await page.fill('#input', '等待时的消息');
  await page.press('#input', 'Enter');
  await page.locator('#historyStatus', { hasText: '还在等后台' }).waitFor();
  await page.click('[data-do=cancel-pending]');
  assert.equal(await page.inputValue('#input'), '等待时的消息');
  assert.equal(await page.evaluate(() => actions.filter(([m]) => m === 'session.send').length), 0);
  await page.evaluate(() => { window.delaySend = true; document.querySelector('#send').click(); document.querySelector('#send').click(); });
  await settle(page, 'finishRead');
  await page.locator('#historyStatus', { hasText: '正在恢复，好了就发送' }).waitFor();
  assert.deepEqual(await page.evaluate(() => actions.filter(([m]) => m === 'session.send')), [['session.send', 'previous']]);
  await page.click('#bar [data-id=term]');
  await page.getByText('正在打开终端').waitFor();
  assert.ok(!await page.evaluate(() => actions.some(([m]) => m === 'terminal.attach')));
  await page.evaluate(() => finishSend());
  await page.locator('#term.native').waitFor();
}, { navigation: true });

test('历史核对：不回、旧回执晚到、报错重试均不得自动重发', async ({ page }) => {
  await page.evaluate(async () => {
    (await import('app/js/chat/transcript.js')).WAIT.bind = 700;
    window.delayHistory = true; releaseInit();
  });
  await page.waitForFunction(() => !!window.releaseRestore);
  await settle(page, 'releaseRestore');
  await page.fill('#input', '仍在草稿');
  await page.press('#input', 'Enter');
  await page.locator('#historyStatus', { hasText: '超时' }).waitFor();
  assert.ok(await page.isVisible('#send'));
  await page.evaluate(() => { window.delayHistory = false; window.failHistory = true; });
  await page.click('#historyStatus [data-do=retry]');
  await page.locator('#historyStatus', { hasText: '记录文件暂时打不开' }).waitFor();
  assert.equal(await page.inputValue('#input'), '仍在草稿');
  await page.evaluate(() => { window.failHistory = false; });
  await page.click('#historyStatus [data-do=retry]');
  await page.locator('#send:enabled').waitFor();
  await settle(page, 'finishRead');
  assert.equal(await page.inputValue('#input'), '仍在草稿');
  assert.ok(!await page.evaluate(() => actions.some(([m]) => m === 'session.send')));
  await page.click('#send');
  assert.equal(await page.evaluate(() => actions.filter(([m]) => m === 'session.send').length), 1);
}, { navigation: true });

test('历史会话：先只读，发送时恢复；失败保留文字', async ({ page }) => {
  await page.click('#tree [data-id=s2]');
  await ready(page, '提醒');
  await page.click('#bar [data-id=term]');
  await page.getByText('没有在运行').waitFor();
  await page.click('.err button');
  await ready(page, '提醒');
  await page.click('[data-act=resume]');
  await page.fill('#input', '改成二十分钟');
  await page.press('#input', 'Enter');
  await page.locator('#now', { hasText: '正在恢复会话' }).waitFor();
  await page.type('#input', '再补一句');
  await page.locator('#dockNote', { hasText: '会话没能恢复' }).waitFor();
  // 明确没发出：从对话里移走，接在正写的后面，不盖住。
  assert.equal(await page.inputValue('#input'), '再补一句\n改成二十分钟');
  await page.locator('#dockNote', { hasText: '内容接在输入框原有内容的后面' }).waitFor();
  assert.equal(await page.locator('.msg.user').count(), 1);
  await page.fill('#input', '改成二十分钟');
  assert.equal(await page.locator('#now .now').count(), 0);
  await page.click('[data-act=resume]');
  await page.press('#input', 'Enter');
  await page.locator('#now', { hasText: '正在恢复会话' }).waitFor();
  await page.locator('.msg .md', { hasText: '好的，我按' }).waitFor();
});

test('排队和不确定回执不自动重发，连点只发送一次', async ({ page }) => {
  await page.click('[data-id=t1].agent');
  await ready(page, '缺测的时段');
  for (const status of ['queued', 'uncertain']) {
    await page.evaluate((s) => { demo.flags.delivery = s; }, status);
    await page.fill('#input', status);
    await page.evaluate(() => { const b = document.querySelector('#send'); b.click(); b.click(); });
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-busy') === 'false');
    const row = page.locator('.msg.user', { hasText: status });
    await row.getByText(status === 'queued' ? '正在发送' : '未确认是否发出，文字可能还在终端输入框。打开终端核对，不要重复发送').waitFor();
    if (status === 'uncertain') await row.getByRole('button', { name: '打开终端' }).waitFor();
  }
  const ids = await page.evaluate(() => demo.log.filter(([k]) => k === 'send').map(([, id]) => id));
  assert.equal(ids.length, 2);
  assert.equal(new Set(ids).size, 2);
});

test('迟到失败只放回原会话，不改当前草稿', async ({ page }) => {
  await page.click('#tree [data-id=s2]');
  await ready(page, '提醒');
  await page.click('[data-act=resume]');
  await page.fill('#input', '稍后再试');
  await page.press('#input', 'Enter');
  await page.click('[data-id=t1].agent');
  await ready(page, '缺测的时段');
  await page.fill('#input', '当前草稿');
  await page.waitForTimeout(1200);
  assert.equal(await page.inputValue('#input'), '当前草稿');
  assert.equal(await page.innerText('#dockNote'), '');
  await page.click('#tree [data-id=s2]');
  await page.getByText('会话没能恢复，消息没有发出').waitFor();
  assert.equal(await page.inputValue('#input'), '稍后再试');
});

test('读取中、读取失败、没有历史、新会话', async ({ page }) => {
  await page.click('[data-scene=loading]');
  await page.getByText('正在读取会话记录').waitFor();
  await page.click('[data-scene=error]');
  await page.getByText('没能读取这个会话的记录').waitFor();
  await page.click('[data-do=retry]');
  await ready(page, '打印');
  await page.click('[data-scene=empty]');
  await page.locator('#recent', { hasText: '还没有会话' }).waitFor();
  await page.click('[data-do=pick-project]');
  await page.click('#pop [data-id=shift]');
  await page.locator('#recent', { hasText: '换班' }).waitFor();
  await page.click('[data-key=ag-pi]');
  assert.equal(await page.getAttribute('[data-key=ag-pi]', 'aria-pressed'), 'true');
});

test('新会话先用临时编号，换成正式编号后草稿还在', async ({ page }) => {
  await page.click('#newBtn');
  await page.fill('#input', '给首页加个日历');
  await page.press('#input', 'Enter');
  await page.locator('.msg .md', { hasText: '好的，我按' }).waitFor();
  const before = await page.getAttribute('.agent[aria-current]', 'data-id');
  await page.fill('#input', '写到一半的草稿');
  await page.waitForFunction((id) => document.querySelector('.agent[aria-current]')?.dataset.id === `real-${id}`, before, { timeout: 15000 });
  assert.equal(await page.inputValue('#input'), '写到一半的草稿');
  await page.click('.agent[data-id=s4]');
  await ready(page, '导出');
  await page.click(`.agent[data-id="real-${before}"]`);
  await ready(page, '首页');
  assert.equal(await page.inputValue('#input'), '写到一半的草稿');
  assert.equal(await page.locator('.msg.user', { hasText: '日历' }).count(), 1);
});

test('下一句预测：显示、Tab 接受、打字消失、清空再现', async ({ page, shot }) => {
  await openFiles(page);
  const ghost = page.locator('#ghost');
  await ghost.waitFor();
  assert.match(await ghost.innerText(), /加开二楼阅览室[\s\S]*Tab 接受/);
  assert.match(await page.textContent('#ghostSay'), /预测的下一句：.*按 Tab 接受/);
  await page.focus('#input');
  await shot('下一句预测');
  await page.keyboard.type('先');
  assert.ok(await ghost.isHidden());
  await page.keyboard.press('Tab');
  assert.notEqual(await page.evaluate(() => document.activeElement.id), 'input', '有内容时 Tab 正常移动焦点');
  await page.fill('#input', '');
  assert.ok(await ghost.isVisible());
  await page.focus('#input');
  await page.evaluate(() => { const e = new KeyboardEvent('keydown', { key: 'Tab', isComposing: true, bubbles: true, cancelable: true }); document.querySelector('#input').dispatchEvent(e); });
  assert.equal(await page.inputValue('#input'), '', '组字时不接受');
  await page.keyboard.press('Shift+Tab');
  assert.notEqual(await page.evaluate(() => document.activeElement.id), 'input');
  await page.focus('#input');
  await page.keyboard.press('Tab');
  assert.match(await page.inputValue('#input'), /^周三和周六加开/);
  assert.equal(await page.evaluate(() => document.activeElement.id), 'input');
  assert.equal(await page.locator('.msg.user').count(), 1, '没有自动发送');
  await page.evaluate(() => demo.patch('g1', { suggestion: null }));
  await page.fill('#input', '');
  assert.ok(await ghost.isHidden());
});

/* ---------- 文件 ---------- */
test('文件 1：链接和路径可点，聊天不离开', async ({ page, shot }) => {
  await openFiles(page);
  await page.evaluate(() => { document.querySelector('#scroll').scrollTop = 0; });
  await page.waitForTimeout(300);
  await shot('聊天里的文件链接');
  const texts = await page.locator('#log .flink').allInnerTexts();
  for (const want of ['booking/services.py:31', 'docs/预约流程.md', 'booking/models.py', 'reports/每周入座率.csv', 'docs/会议 12:30.md', '网页版报告', 'PDF']) assert.ok(texts.includes(want), `缺少 ${want}：${texts}`);
  assert.equal(await page.locator('#log .flink .flink').count(), 0);
  assert.equal(await page.locator('#log .files .path a').count() > 0, true);
  await page.click('#log .flink >> text=docs/预约流程.md');
  await page.locator('#panel .p-md h1').waitFor();
  assert.ok(await page.locator('#log').isVisible());
  await page.waitForFunction(() => document.querySelectorAll('#panel .diagram img').length === 1 && document.querySelector('#panel .katex') && [...document.querySelectorAll('#panel .p-md img')].every((i) => i.naturalWidth));
  assert.equal(await page.locator('#panel .task').count(), 4);
  assert.ok(await page.locator('#panel .hljs-keyword').count() > 0);
  await shot('Markdown 预览');
  await page.evaluate(() => { [...document.querySelectorAll('#panel h2')].find((h) => h.textContent.includes('各阅览室')).scrollIntoView(); });
  await page.waitForTimeout(200);
  await shot('表格、图片与公式');
});

test('文件 2：代码定位、CSV、网页、PDF、图片、其他类型', async ({ page, shot }) => {
  await openFiles(page);
  await page.click('.bubble .flink');
  await page.locator('#panel .hit').waitFor();
  const at = await page.evaluate(() => {
    const hit = document.querySelector('.hit').getBoundingClientRect(), box = document.querySelector('.p-view').getBoundingClientRect();
    const no = document.querySelector('.source .no'), lh = parseFloat(getComputedStyle(no).lineHeight);
    return { inside: hit.top > box.top && hit.bottom < box.bottom, line: Math.round((hit.top - no.getBoundingClientRect().top) / lh) + 1 };
  });
  assert.deepEqual(at, { inside: true, line: 31 });
  await shot('代码定位');
  await page.click('#log .flink >> text=每周入座率.csv');
  await page.locator('.p-table td').first().waitFor();
  assert.equal(await page.locator('.p-table tbody tr').count(), 84);
  assert.ok(await page.locator('.p-table td', { hasText: '考试周, 延长开放' }).count() > 0);
  await page.click('#log .flink >> text=网页版报告');
  await page.frameLocator('.p-frame').locator('h1').waitFor();
  assert.equal(await page.frameLocator('.p-frame').locator('script').count(), 0);
  assert.equal(await page.frameLocator('.p-frame').locator('h1').evaluate((n) => getComputedStyle(n).fontSize), '22px', '同目录样式生效');
  await page.click('#log .flink >> text=PDF');
  await page.locator('iframe[src^="blob:"]').waitFor();
  await open(page, `${SEAT}/static/seat-map.svg`);
  await page.waitForFunction(() => document.querySelector('.p-page:not([hidden]) .p-pic img')?.naturalWidth > 0);
  await open(page, `${SEAT}/data/archive.zip`);
  await page.getByText('这种文件不能在这里预览').waitFor();
  await page.locator('.p-page:not([hidden])').getByText('用默认应用打开').click();
  assert.deepEqual(await page.evaluate(() => demo.log.at(-1)), ['external', '/Users/demo/work/seat-booking/data/archive.zip']);
}, { expectCsp: true });

test('左栏调宽：拖动、键盘、双击恢复、记住，窄窗口给聊天留地方', async ({ page, shot }) => {
  const width = (id = 'side') => page.evaluate((x) => document.getElementById(x).offsetWidth, id);
  const w0 = await width();
  const drag = async (by) => { const g = await page.locator('#sideGrip').boundingBox(); await page.mouse.move(g.x + 4, g.y + 200); await page.mouse.down(); await page.mouse.move(g.x + 4 + by, g.y + 200, { steps: 5 }); await page.mouse.up(); };
  // 悬停只换光标，不画线；左栏的滚动条和按钮照常能点。
  const g = await page.locator('#sideGrip').boundingBox();
  await page.mouse.move(g.x + 4, g.y + 200);
  assert.deepEqual(await page.evaluate(() => [getComputedStyle(document.querySelector('#sideGrip')).cursor, getComputedStyle(document.querySelector('#sideGrip'), '::after').content]), ['col-resize', 'none']);
  await drag(60);
  assert.equal(await width(), w0 + 60);
  assert.equal(await page.locator('#win.dragging').count(), 0);
  assert.deepEqual(await page.evaluate(() => { const a = document.querySelector('#side').getBoundingClientRect(), b = document.querySelector('#main').getBoundingClientRect(); return a.right - b.left; }), 0);
  await shot('L1 左栏调宽');
  await drag(600); assert.equal(await width(), 440, '最宽');
  await drag(-600); assert.equal(await width(), 220, '最窄');
  await page.focus('#sideGrip'); await page.keyboard.press('ArrowRight');
  assert.equal(await width(), 244);
  assert.equal(await page.getAttribute('#sideGrip', 'aria-valuenow'), '244');
  // 收起再展开还是这个宽度；单独点一下不算改过。
  await page.click('#sideToggle'); await page.waitForFunction(() => document.querySelector('#side').getBoundingClientRect().right <= document.querySelector('#win').getBoundingClientRect().left + 1);
  await page.click('#sideToggle'); await page.waitForFunction(() => document.querySelector('#side').getBoundingClientRect().left >= document.querySelector('#win').getBoundingClientRect().left);
  assert.equal(await width(), 244);
  await page.locator('#sideGrip').dblclick();
  assert.equal(await width(), w0, '双击恢复');
  // 重新打开还记得（保存的是用户拖出来的宽度）。
  await drag(30);
  assert.equal(await page.evaluate(async () => (await import('app/js/store.js')).store.prefs.sidebarWidth), w0 + 30);
  await page.evaluate(async () => { const { store } = await import('app/js/store.js'); const { layoutSide } = await import('app/js/sidebar/width.js'); store.prefs.sidebarWidth = 999; layoutSide(); });
  assert.equal(await width(), 440, '存的数不合理也守上限');
  await page.locator('#sideGrip').dblclick();
  // 拖宽后窗口变窄：聊天至少留 420，变宽后恢复。
  await drag(140);
  await page.setViewportSize({ width: 800, height: 800 });
  await page.waitForFunction(() => document.querySelector('#main').offsetWidth >= 420);
  await page.setViewportSize({ width: 700, height: 800 });
  assert.ok(await page.locator('#sideGrip').isHidden(), '浮在上面时不能拖');
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.waitForFunction((w) => document.querySelector('#side').offsetWidth === w, w0 + 140);
  // 右侧面板并排时，拖左栏不把它挤成浮层。
  await page.locator('#sideGrip').dblclick();
  await openFiles(page);
  await page.click('#log .flink >> text=docs/预约流程.md');
  await page.locator('#panel .p-md').waitFor();
  assert.equal(await page.locator('.win.panel-over').count(), 0);
  await drag(600);
  assert.equal(await page.locator('.win.panel-over').count(), 0);
  assert.ok(await width('main') >= 420);
  // 放大面板时左边界跟着左栏走。
  await page.click('#pMax');
  assert.equal(await page.evaluate(() => document.querySelector('#panel').getBoundingClientRect().left - document.querySelector('#side').getBoundingClientRect().right), 0);
});

test('文件 3：拖宽、键盘调宽、放大、标签、动作', async ({ page, shot }) => {
  await openFiles(page);
  await page.click('#log .flink >> text=docs/预约流程.md');
  await page.locator('#panel .p-md').waitFor();
  const width = () => page.evaluate(() => document.querySelector('#panel').offsetWidth);
  const w0 = await width();
  const g = await page.locator('#grip').boundingBox();
  await page.mouse.move(g.x + 4, g.y + 300); await page.mouse.down(); await page.mouse.move(g.x - 96, g.y + 300, { steps: 4 }); await page.mouse.up();
  assert.equal(await width(), w0 + 100);
  await page.focus('#grip'); await page.keyboard.press('ArrowRight');
  assert.equal(await width(), w0 + 76);
  await page.click('#pMax');
  assert.ok(await width() > 1000);
  await page.click('#pMax');
  await page.click('#log .flink >> text=booking/models.py');
  await page.locator('.source').waitFor();
  assert.equal(await page.locator('.p-tab').count(), 2);
  await page.focus('#pTabs [aria-selected=true]'); await page.keyboard.press('ArrowLeft');
  assert.match(await page.innerText('#pTabs .on'), /预约流程/);
  await page.click('[data-do=p-copy]'); await page.click('[data-do=p-reveal]'); await page.click('[data-do=p-external]');
  const log = (await page.evaluate(() => demo.log)).filter(([k]) => k !== 'resolve').map(([k]) => k);
  assert.deepEqual(log, ['copy', 'reveal', 'external']);
  await page.click('#pInfo [data-id=code]');
  await page.locator('.p-page:not([hidden]) .source').waitFor();
  await page.click('[data-do=p-reload]');
  for (let n = 2; n > 0; n--) await page.locator('#pTabs .on .shut').click();
  assert.ok(await page.locator('#panel').isHidden());
});

test('文件 4：从项目菜单打开文件夹，展开、键盘、搜索', async ({ page, shot }) => {
  await page.hover('[data-proj=seat]');
  await page.click('[data-key=o-seat]');
  await page.click('[data-do=side-folder]');
  await page.locator('.d-row', { hasText: 'manage.py' }).waitFor();
  await page.click('.d-row >> text=booking');
  await page.locator('.d-row', { hasText: 'services.py' }).waitFor();
  await page.click('.d-row >> text=tests');
  await page.locator('.d-row', { hasText: 'test_race.py' }).waitFor();
  await page.click('.d-row >> text=docs');
  await page.locator('.d-row', { hasText: 'errors.md' }).waitFor();
  await shot('文件夹浏览');
  await page.keyboard.press('Meta+p');
  assert.equal(await page.evaluate(() => document.activeElement.matches('.d-find input')), true);
  await page.keyboard.type('race');
  await page.locator('.d-row mark').waitFor();
  assert.equal(await page.locator('.d-row').count(), 1);
  await page.keyboard.press('ArrowDown'); await page.keyboard.press('Enter');
  await page.locator('.source').waitFor();
  assert.match(await page.innerText('#pTabs .on'), /test_race/);
});

test('文件 5：图在深浅主题下重画、可看源码、可放大，网页链接走浏览器', async ({ page, shot }) => {
  await openFiles(page);
  await page.waitForFunction(() => document.querySelectorAll('#log .diagram img').length === 2);
  const src = () => page.getAttribute('#log .diagram img >> nth=0', 'src');
  const light = await src();
  await page.click('#setBtn'); await page.click('#ask [data-id=dark]'); await page.keyboard.press('Escape');
  await page.waitForFunction((old) => document.querySelector('#log .diagram img').src !== old, light);
  await page.evaluate(() => document.querySelectorAll('#log h2')[0].scrollIntoView());
  await page.waitForTimeout(200);
  await shot('深色：图与图表');
  await page.locator('#log [data-do=diagram-source]').first().click();
  assert.match(await page.locator('#log .diagram pre').first().innerText(), /^flowchart LR/);
  await page.locator('#log .diagram header [data-do=zoom]').last().click();
  assert.ok(await page.locator('#zoom img').isVisible());
  await page.keyboard.press('Escape');
  assert.ok(await page.locator('#zoom').isHidden());
  await page.click('#log a[data-do=url]');
  assert.deepEqual((await page.evaluate(() => demo.log)).at(-1), ['openUrl', 'https://docs.djangoproject.com/']);
});

test('文件 6：不存在、太大、没权限、正在读取', async ({ page }) => {
  await open(page, `${SEAT}/data/server.log`);
  await page.getByText('46.0 MB').waitFor();
  await open(page, `${SEAT}/data/keys.txt`);
  await page.getByText('没有读取权限').waitFor();
  await open(page, `${SEAT}/docs/没有这个.md`);
  await page.getByText('找不到这个文件').waitFor();
  await open(page, `${SEAT}/data/slow.txt`);
  await page.getByText('正在读取 slow.txt').waitFor();
  await page.locator('.source', { hasText: '读得慢' }).waitFor();
  await open(page, '/Users/demo/notes/会议记录.md');
  await page.getByText('不在项目里').waitFor();
});

test('文件 7：agent 改动后自动更新并保持位置，删除有提示', async ({ page }) => {
  const md = `${SEAT}/docs/预约流程.md`, py = `${SEAT}/booking/services.py`;
  await open(page, md);
  await page.waitForFunction(() => document.querySelector('#panel .diagram img') && document.querySelector('#panel .katex'));
  const top = (sel, text) => page.evaluate(([s, t]) => [...document.querySelectorAll(s)].find((n) => n.textContent.includes(t)).getBoundingClientRect().top, [sel, text]);
  await page.evaluate(() => { [...document.querySelectorAll('#panel h2')].find((h) => h.textContent.includes('还没做完')).scrollIntoView(); });
  const a = await top('#panel h2', '还没做完');
  await page.click('[data-act=edit]');
  await page.locator('#panel .p-md', { hasText: 'agent 刚刚加上的' }).waitFor();
  assert.ok(Math.abs(await top('#panel h2', '还没做完') - a) < 1.5, 'Markdown 位置移动了');
  await open(page, py);
  await page.locator('.p-page:not([hidden]) .source').waitFor();
  await page.waitForTimeout(150);
  const scroll = () => page.evaluate(() => document.querySelector('.p-page:not([hidden]) .p-view').scrollTop);
  await page.evaluate(() => { document.querySelector('.p-page:not([hidden]) .p-view').scrollTop = 1800; });
  const lh = await page.evaluate(() => parseFloat(getComputedStyle(document.querySelector('.source')).lineHeight));
  await page.evaluate((p) => demo.editFile(p), py);
  await page.locator('.source', { hasText: 'agent 刚刚加上的' }).waitFor();
  assert.ok(Math.abs(await scroll() - 1800 - lh) < 1.5, '前面加了一行，正在看的内容应留在原处');
  await page.evaluate((p) => demo.deleteFile(p), py);
  await page.getByText('文件已被移动或删除').waitFor();
  assert.ok(await page.locator('.p-page:not([hidden]) .source').isVisible());
});

test('按项目保留标签、展开的文件夹和阅读位置', async ({ page }) => {
  await openFiles(page);
  await page.click('#log .flink >> text=docs/会议 12:30.md');
  await page.getByText('文件名里有冒号和空格').waitFor();
  await page.click('.bubble .flink');
  await page.locator('#panel .hit').waitFor();
  await page.evaluate(() => { document.querySelector('.p-page:not([hidden]) .p-view').scrollTop = 1500; });
  await page.keyboard.press('Meta+p');
  await page.click('.d-row >> text=booking');
  await page.locator('.d-row', { hasText: 'services.py' }).waitFor();
  await page.click('#pTabs >> text=services.py');
  await page.click('.agent[data-id=t1]');
  await ready(page, '缺测的时段');
  assert.ok(await page.locator('#panel').isHidden(), '另一个项目没有打开过文件');
  assert.deepEqual(await page.evaluate(() => demo.watched), []);
  await page.evaluate((p) => demo.editFile(p, (t) => `${t}\n# 离开时加上的一行\n`), `${SEAT}/booking/services.py`);
  await page.click('.agent[data-id=g1]');
  await page.locator('.source', { hasText: '离开时加上的一行' }).waitFor({ state: 'attached' });
  assert.equal(await page.locator('.p-tab').count(), 3);
  assert.equal(await page.evaluate(() => document.querySelector('.p-page:not([hidden]) .p-view').scrollTop), 1500);
  await page.click('#pTabs >> text=seat-booking');
  assert.ok(await page.locator('.d-row', { hasText: 'services.py' }).isVisible());
});

/* ---------- 安全 ---------- */
test('恶意内容：聊天、Markdown 文件、网页预览都不执行也不联网', async ({ page, external }) => {
  await page.evaluate(() => demo.open('x1'));
  await ready(page, '正常文字');
  await page.waitForFunction(() => document.querySelector('#log .diagram img'));
  const scan = (root) => page.evaluate((sel) => {
    const host = document.querySelector(sel);
    const bad = [];
    for (const n of host.querySelectorAll('script,iframe,form,input,style,object,embed,svg a')) bad.push(n.tagName);
    for (const n of host.querySelectorAll('*')) for (const a of n.attributes) {
      if (/^on/i.test(a.name) || /^\s*(javascript|vbscript|data:text)/i.test(a.value)) bad.push(`${n.tagName} ${a.name}=${a.value}`);
      if (a.name === 'id') bad.push(`id=${a.value}`);
    }
    for (const n of host.querySelectorAll('img')) if (/^https?:/.test(n.src)) bad.push(n.src);
    for (const n of host.querySelectorAll('.composer,[data-do=p-close],[data-do=send]')) bad.push(n.className);
    return bad.filter((x) => !/^id=(MJX|katex)/.test(x));
  }, root);
  assert.deepEqual(await scan('#rows'), []);
  assert.ok(await page.locator('#rows .netimg').count() === 1);
  await open(page, `${SEAT}/docs/不可信示例.md`);
  await page.locator('#panel .p-md .diagram img').waitFor();
  assert.deepEqual(await scan('#panel .p-md'), []);
  await open(page, `${SEAT}/reports/index.html`);
  await page.frameLocator('.p-frame').locator('h1').waitFor();
  await page.waitForTimeout(500);
  assert.equal(await page.evaluate(() => window.pwned), undefined);
  assert.equal(await page.getAttribute('.p-frame', 'sandbox'), 'allow-same-origin');
  assert.equal(await page.frameLocator('.p-frame').locator('a[href]').count(), 0);
  assert.deepEqual(external, []);
}, { expectCsp: true });

test('路径识别不误判', async ({ page }) => {
  const got = await page.evaluate(async () => {
    const { findPaths } = await import('app/js/content/paths.js');
    const pick = (s) => findPaths(s).map((o) => o.map((x) => x.path + (x.line ? `:${x.line}${x.lineEnd ? `-${x.lineEnd}` : ''}` : '')).join('|'));
    return Object.fromEntries(['改了 src/app.rs:12，还有 a/b/c.py:3-9。', '见 a.rs:42:7 和 b.ts#L5-L12。', '看 /Users/a/b.md 和 ./x.ts、~/n.txt', '请看docs/a.md', 'README.md 里写了', 'crates/x/y.rs#L20', 'and/or 读/写 3/4 12/30', 'https://a.com/b.html 和 example.com/a/b', '版本 1.2.3，耗时 3.5s', 'e.g. 这样 i.e. 那样', 'user@host.com', '.github/workflows/ci.yml', 'v0.9.1/notes'].map((s) => [s, pick(s)]));
  });
  assert.deepEqual(got, {
    '改了 src/app.rs:12，还有 a/b/c.py:3-9。': ['src/app.rs:12|src/app.rs:12', 'a/b/c.py:3-9|a/b/c.py:3-9'],
    '见 a.rs:42:7 和 b.ts#L5-L12。': ['a.rs:42:7|a.rs:42', 'b.ts#L5-L12|b.ts:5-12'],
    '看 /Users/a/b.md 和 ./x.ts、~/n.txt': ['/Users/a/b.md', './x.ts', '~/n.txt'],
    '请看docs/a.md': ['请看docs/a.md|docs/a.md'],
    'README.md 里写了': ['README.md'],
    'crates/x/y.rs#L20': ['crates/x/y.rs#L20|crates/x/y.rs:20'],
    'and/or 读/写 3/4 12/30': [],
    'https://a.com/b.html 和 example.com/a/b': [],
    '版本 1.2.3，耗时 3.5s': [],
    'e.g. 这样 i.e. 那样': [],
    'user@host.com': [],
    '.github/workflows/ci.yml': ['.github/workflows/ci.yml'],
    'v0.9.1/notes': [],
  });
});

test('键盘：每个按钮都有名称，Tab 能走遍各区', async ({ page }) => {
  await openFiles(page);
  await page.click('#log .flink >> text=docs/预约流程.md');
  await page.locator('#panel .p-md').waitFor();
  const unnamed = await page.evaluate(() => [...document.querySelectorAll('#win button, #win input, #win textarea, #win a')].filter((b) => b.checkVisibility() && !(b.getAttribute('aria-label') || b.textContent.trim() || b.placeholder)).map((b) => b.outerHTML.slice(0, 120)));
  assert.deepEqual(unnamed, []);
  await page.focus('#newBtn');
  const areas = new Set();
  for (let i = 0; i < 160; i++) { // 每条消息的操作各占一站
    await page.keyboard.press('Tab');
    const [area, ring] = await page.evaluate(() => { const a = document.activeElement; const id = a.closest('#tree, #agents, #bar, #rows, .composer, .p-tabs, #pInfo, #pBody')?.matches('*') ? (a.closest('#tree, #agents, #bar, #rows, .composer, .p-tabs, #pInfo, #pBody').id || a.closest('.composer, .p-tabs').className) : ''; return [id, getComputedStyle(a).outlineStyle !== 'none' || a.matches('input, textarea') || (a.matches('.grip') && getComputedStyle(a, '::after').width === '2px') || (a.matches('.split-grip') && getComputedStyle(a, '::after').height === '2px' && a.matches(':focus-visible')) || a.closest('iframe') !== null || a === document.body]; });
    if (area) areas.add(area);
    assert.ok(ring, '焦点看不见');
    if (areas.has('pBody')) break;
  }
  for (const want of ['tree', 'agents', 'bar', 'rows', 'composer', 'p-tabs', 'pInfo', 'pBody']) assert.ok(areas.has(want), `Tab 走不到 ${want}：${[...areas]}`);
  await page.click('#pMax');
  assert.equal(await page.evaluate(() => document.querySelector('#main').inert), true, '被盖住的聊天不接收焦点');
  await page.keyboard.press('Escape');
  assert.ok(await page.locator('#panel').isHidden());
  assert.equal(await page.evaluate(() => document.querySelector('#main').inert), false);
});

/* ---------- 性能 ---------- */
test('5000 条消息：首屏、滚动耗时、翻历史不跳', async ({ page, report }) => {
  const t0 = Date.now();
  await page.click('[data-scene=long]');
  await ready(page, '批照片');
  report(`打开到可读 ${Date.now() - t0} ms`);
  const result = await page.evaluate(async () => {
    const frame = () => new Promise((r) => requestAnimationFrame(r));
    const sc = document.querySelector('#scroll');
    const firstVisible = () => { const top = sc.getBoundingClientRect().top; const el = [...document.querySelectorAll('#rows .msg')].find((n) => n.getBoundingClientRect().bottom > top + 1); return [el.dataset.id, el.getBoundingClientRect().top]; };
    const place = (id) => document.querySelector(`#rows [data-id="${id}"]`)?.getBoundingClientRect().top;
    // 一直往上翻，直到 5000 条全部读入；每次读入前后，正在看的那条不能动。
    let jump = 0, pages = 0;
    const started = performance.now();
    while (document.querySelector('#older').textContent !== '' || document.querySelector('#older').children.length) {
      sc.scrollTop = 300;
      await frame(); await frame();
      const [id, y] = firstVisible();
      const h = sc.scrollHeight;
      const until = performance.now() + 3000;
      while (sc.scrollHeight === h && document.querySelector('#older').children.length && performance.now() < until) await frame();
      await frame();
      const now = place(id);
      if (now !== undefined) jump = Math.max(jump, Math.abs(now - y));
      if (++pages > 200) break;
    }
    const loadMs = performance.now() - started;
    // 每帧滚 900 像素，来回滚完整个会话的一段，再跳到各处。
    // 先量空转时一帧多长，后面的门槛按它算，不写死刷新率。
    const idle = [];
    for (let i = 0; i < 30; i++) { const t = performance.now(); await frame(); idle.push(performance.now() - t); }
    const tick = idle.sort((a, b) => a - b)[15];
    const work = [];
    let rows = 0;
    for (let i = 0; i < 400; i++) {
      const t = performance.now();
      sc.scrollTop += i < 200 ? 900 : -900;
      await frame();
      work.push(performance.now() - t);
      rows = Math.max(rows, document.querySelectorAll('#rows .msg').length);
    }
    const jumps = [];
    for (let i = 0; i <= 20; i++) { const t = performance.now(); sc.scrollTop = (sc.scrollHeight * i) / 20; await frame(); await frame(); jumps.push(performance.now() - t); if (!document.querySelectorAll('#rows .msg').length) jumps.push(9999); }
    work.sort((a, b) => a - b);
    return { tick, pages, loadMs, jump, rows, median: work[200], p95: work[380], max: work[399], jumpMax: Math.max(...jumps), height: sc.scrollHeight };
  });
  report(`读入全部 ${result.pages} 页 ${Math.round(result.loadMs)} ms，总高 ${Math.round(result.height)} px，同时存在 ${result.rows} 条`);
  report(`一帧 ${result.tick.toFixed(1)} ms；滚动每帧 中位 ${result.median.toFixed(1)} / 95% ${result.p95.toFixed(1)} / 最长 ${result.max.toFixed(1)} ms；跳转最长 ${result.jumpMax.toFixed(1)} ms；翻页位移最大 ${result.jump.toFixed(2)} px`);
  assert.ok(result.jump <= 1.5, `翻历史时移动了 ${result.jump}`);
  assert.ok(result.rows < 80);
  assert.ok(result.p95 < result.tick * 2 + 1, `95% ${result.p95.toFixed(1)} ms，一帧 ${result.tick.toFixed(1)} ms`);
  // 往上看的时候来了新内容，不能动。
  const moved = await page.evaluate(async () => {
    const frame = () => new Promise((r) => requestAnimationFrame(r));
    const sc = document.querySelector('#scroll');
    sc.scrollTop = sc.scrollHeight / 2; await frame(); await frame(); await frame();
    const el = [...document.querySelectorAll('#rows .msg')].find((n) => n.getBoundingClientRect().top > sc.getBoundingClientRect().top);
    const y = el.getBoundingClientRect().top;
    demo.patch('f3', { ops: [{ op: 'upsert', message: { id: 'late', role: 'assistant', state: 'streaming', blocks: [{ id: 'x', type: 'text', md: '新内容' }] } }] });
    for (let i = 0; i < 30; i++) { demo.patch('f3', { ops: [{ op: 'text', messageId: 'late', blockId: 'x', append: `\n\n第 ${i} 段` }] }); await frame(); }
    return Math.abs(el.getBoundingClientRect().top - y);
  });
  assert.ok(moved < 1, `新内容到来时移动了 ${moved}`);
}, { alone: true });

/* ---------- 外观 ---------- */
for (const theme of ['light', 'dark']) {
  test(`外观 ${theme}：900–1700 宽不溢出，文字对比度 4.5`, async ({ page, shot, report }) => {
    let lowest = 99;
    for (const [scene, prepare] of [
      ['聊天', () => page.click('[data-scene=chat]')],
      ['文件', async () => { await openFiles(page); await page.click('#log .flink >> text=docs/预约流程.md'); await page.locator('#panel .p-md').waitFor(); }],
      ['文件夹', async () => { await page.keyboard.press('Meta+p'); await page.locator('.d-row').first().waitFor(); }],
      ['终端', async () => { await page.evaluate(() => demo.open('s1')); await page.click('#bar [data-id=term]'); await page.waitForTimeout(100); }],
      ['新会话', async () => { await page.click('[data-do=p-close]'); await page.click('[data-scene=new]'); }],
    ]) {
      await page.setViewportSize({ width: 1440, height: 900 });
      await prepare();
      for (const width of [900, 1000, 1200, 1440, 1700]) {
        await page.setViewportSize({ width, height: 900 });
        await page.waitForTimeout(120);
        const over = await page.evaluate(overflow);
        assert.deepEqual(over, [], `${scene} ${width}`);
        if (width === 900 && scene === '文件') await shot(`${theme === 'dark' ? '深色' : '浅色'} 900 宽`);
      }
      const c = await page.evaluate(contrast);
      assert.deepEqual(c.bad, [], `${scene} 对比度`);
      lowest = Math.min(lowest, c.lowest);
    }
    report(`最低对比度 ${lowest.toFixed(2)}`);
  }, { theme });
}

function overflow() {
  const bad = [];
  const win = document.querySelector('#win').getBoundingClientRect();
  if (document.documentElement.scrollWidth > innerWidth) bad.push('page');
  for (const el of document.querySelectorAll('#main .bar, #main .bar *, .composer, .composer *, .p-info, .p-info button, .p-tabs > button, #log, .msg, .files, .ask, .start .col > *')) {
    const r = el.getBoundingClientRect();
    if (!r.width || el.closest('.sr') || el.matches('option')) continue;
    if (r.right > win.right + 1 || r.left < win.left - 1) bad.push(`${el.tagName}.${el.getAttribute('class')} ${Math.round(r.left)}-${Math.round(r.right)}`);
  }
  const main = document.querySelector('#main').getBoundingClientRect();
  for (const el of document.querySelectorAll('#main .composer, #main .bar .ends')) if (el.getBoundingClientRect().right > main.right + 1) bad.push('超出主区');
  return bad.slice(0, 5);
}

function contrast(root) {
  const parse = (c) => { const m = c.match(/[\d.]+/g).map(Number); return m.length < 4 ? [...m, 1] : m; };
  const lum = ([r, g, b]) => { const f = (v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
  const mix = (a, b) => a.slice(0, 3).map((v, i) => v * a[3] + b[i] * (1 - a[3]));
  const bgOf = (el) => { const stack = []; for (let n = el; n; n = n.parentElement) { const c = parse(getComputedStyle(n).backgroundColor); if (c[3]) stack.push(c); if (c[3] === 1) break; } return stack.reverse().reduce((under, c) => mix(c, under), [255, 255, 255]); };
  let lowest = 99;
  const bad = [];
  const walker = document.createTreeWalker(document.querySelector(root || '#win'), NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const el = walker.currentNode.parentElement;
    if (!walker.currentNode.data.trim() || !el.checkVisibility({ opacityProperty: true, visibilityProperty: true }) || el.closest('.sr, .katex-mathml, button:disabled')) continue;
    const bg = bgOf(el), fg = mix(parse(getComputedStyle(el).color), bg);
    const [a, b] = [lum(fg), lum(bg)].sort((x, y) => y - x);
    const ratio = (a + 0.05) / (b + 0.05);
    lowest = Math.min(lowest, ratio);
    if (ratio < 4.5) bad.push(`${ratio.toFixed(2)} ${el.className} ${walker.currentNode.data.trim().slice(0, 20)}`);
  }
  return { lowest, bad: [...new Set(bad)].slice(0, 6) };
}

/* ---------- 工具 ---------- */
const atEnd = (page) => page.evaluate(() => { const s = document.querySelector('#scroll'); return s.scrollHeight - s.scrollTop - s.clientHeight < 3; });
const ready = (page, text) => page.waitForFunction((t) => document.querySelector('#rows')?.textContent.includes(t), text);
async function openFiles(page) { await page.click('[data-scene=files]'); await ready(page, '文档写好了'); await page.locator('#log .flink').first().waitFor({ state: 'attached' }); await page.evaluate(() => { document.querySelector('#scroll').scrollTop = 0; }); await page.locator('.bubble .flink').waitFor(); }
/** 模拟点击一个文件链接，用来打开聊天里没有提到的文件。 */
const open = (page, path) => page.evaluate((p) => { const a = document.createElement('a'); a.href = '#'; Object.assign(a.dataset, { do: 'file', path: p, kind: 'file', project: 'seat' }); document.querySelector('#main').append(a); a.click(); a.remove(); }, path);

chatCases(test, { ready, atEnd });
sideCases(test, { ready });
manageCases(test);
attachmentCases(test);
originalCases(test);
queueCases(test);
draftCases(test);
reviewCases(test, { ready, contrast });

async function run({ name, fn, options }, browser) {
  const started = Date.now();
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: options.theme || 'light', deviceScaleFactor: shots ? 2 : 1 });
  const page = await context.newPage();
  const notes = [], problems = [], external = [];
  page.on('pageerror', (e) => problems.push(`脚本错误 ${e.message}`));
  page.on('console', (m) => { if (m.type() === 'error' && !(options.expectCsp && /Content Security Policy|sandboxed/.test(m.text()))) problems.push(`控制台 ${m.text().slice(0, 200)}`); });
  page.on('request', (r) => { if (/^(https?|wss?):/.test(r.url())) external.push(r.url()); });
  page.setDefaultTimeout(8000);
  let error = null;
  try {
    if (options.without) await page.addInitScript((names) => { window.demoCapabilities = Object.fromEntries(names.split(',').map((k) => [k, false])); }, options.without);
    if (options.navigation) await page.addInitScript(delayedHost);
    if (options.init) { await page.addInitScript((png) => { window.PNG = png; }, options.init[1]); await page.addInitScript(options.init[0]); }
    await page.goto(pathToFileURL(join(ui, 'demo.html')).href);
    if (options.navigation) { await page.waitForFunction(() => actions.some(([k]) => k === 'app.init')); if (options.ready) { await page.evaluate((name) => window[name](), options.ready); await page.locator('.agent').first().waitFor(); } }
    else await page.locator(options.init ? '#input:enabled' : '#rows .msg').first().waitFor();
    await fn({ page, external, report: (t) => notes.push(t), shot: async (n) => { if (shots) await page.screenshot({ path: join(shots, `${n}.png`) }); } });
    assert.deepEqual(problems, []);
    assert.deepEqual(external, []);
  } catch (e) { error = e; if (process.env.FAIL_SHOT) await page.screenshot({ path: join(process.env.FAIL_SHOT, `fail-${cases.findIndex((c) => c.name === name)}.png`) }).catch(() => {}); }
  await context.close();
  console.log(`${error ? '✗' : '✓'} ${name}（${((Date.now() - started) / 1000).toFixed(1)} 秒）${notes.map((n) => `\n    ${n}`).join('')}${error ? `\n    ${String(error.message).split('\n').slice(0, 12).join('\n    ')}${problems.length ? `\n    ${problems.slice(0, 3).join('\n    ')}` : ''}` : ''}`);
  return !error;
}

execFileSync(process.execPath, [join(ui, 'tools/build-demo.mjs'), '--check'], { stdio: 'inherit' });
const browser = await playwright().chromium.launch({ channel: 'chrome', headless: true });
const list = cases.filter((c) => !only || (only[0].startsWith('!') ? !only.some((x) => c.name.includes(x.replace('!', ''))) : only.some((x) => c.name.includes(x))));
const results = [];
// 量耗时的单独跑，其余并行。
const queue = list.filter((c) => !c.options.alone);
await Promise.all(Array.from({ length: 6 }, async () => { while (queue.length) results.push(await run(queue.shift(), browser)); }));
for (const c of list.filter((x) => x.options.alone)) results.push(await run(c, browser));
await browser.close();
const failed = results.filter((ok) => !ok).length;
console.log(failed ? `${failed} 项没有通过` : `全部 ${results.length} 项通过`);
process.exit(failed ? 1 : 0);
