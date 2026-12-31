// 草稿跨重启：什么时候存、什么时候删、重启后怎么回来。由 run.mjs 载入。
import assert from 'node:assert/strict';

const kept = (page) => page.evaluate(() => Object.fromEntries(demo.drafts));
const until = (page, id, text) => page.waitForFunction(([k, t]) => (demo.drafts.get(k)?.text || '') === t, [id, text]);
const go = async (page, id, text) => { await page.click(`.agent[data-id=${id}]`); await page.locator('#rows .msg', { hasText: text }).first().waitFor(); await page.locator('#input:enabled').waitFor(); };
const writes = (page) => page.evaluate(() => demo.log.filter(([k]) => k === 'draft').map(([, ...x]) => x));
/** 关掉再打开：只带走宿主存着的那些。 */
const restart = async (page, change = {}) => {
  const drafts = { ...await kept(page), ...change };
  await page.addInitScript((d) => { window.demoDrafts = d; }, drafts);
  await page.reload();
  await page.locator('#rows .msg').first().waitFor();
};
const idle = (page, id) => page.evaluate((x) => { const r = demo.records.get(x); demo.patch(x, { state: 'done', controls: { ...r.controls, can: { ...r.controls.can, queue: true } } }); }, id);

export function draftCases(test) {
  test('草稿 1：停下来才写，重启后各会话、各项目的都还在，清空就删', async ({ page, shot }) => {
    await go(page, 't1', '缺测');
    await page.locator('#input').pressSequentially('潮位表还差', { delay: 40 });
    assert.deepEqual(await writes(page), [], '打字过程中不写');
    await until(page, 't1', '潮位表还差');
    assert.equal((await writes(page)).length, 1);
    await page.click('#newBtn');
    await page.locator('.start #input:enabled').waitFor();
    await page.fill('#input', '新会话的第一句');
    await page.waitForFunction(() => [...demo.drafts.keys()].some((k) => k.startsWith('new:')));
    await restart(page);
    await go(page, 't1', '缺测');
    await page.waitForFunction(() => document.querySelector('#input').value === '潮位表还差');
    assert.ok(await page.isEnabled('#send'));
    await shot('N1 重启后草稿还在');
    await page.click('#newBtn');
    await page.waitForFunction(() => document.querySelector('.start #input')?.value === '新会话的第一句');
    await page.fill('#input', '');
    await page.waitForFunction(() => ![...demo.drafts.keys()].some((k) => k.startsWith('new:')), undefined, { timeout: 700 });
    await go(page, 's4', '导出');
    assert.equal(await page.inputValue('#input'), '');
  });

  test('草稿 2：发出就删，没发出照存，不确定的等看到了再删', async ({ page }) => {
    await go(page, 't1', '缺测');
    await idle(page, 't1');
    const write = async (text) => { await page.fill('#input', text); await until(page, 't1', text); };
    const enter = () => page.press('#input', 'Enter');
    await write('第一句');
    await enter();
    await until(page, 't1', '');
    // 很快就发出去的，从头到尾不落盘。
    await restart(page); await go(page, 't1', '缺测'); await idle(page, 't1');
    await page.fill('#input', '很快的一句'); await enter();
    await page.waitForFunction(() => demo.log.some(([k]) => k === 'written'));
    await page.waitForTimeout(1300);
    assert.deepEqual(await writes(page), []);
    // 明确没写进去：回到输入框，也照常存。
    await restart(page); await go(page, 't1', '缺测'); await idle(page, 't1');
    await page.evaluate(() => { demo.flags.refuse = { code: 'busy' }; });
    await page.fill('#input', '没发出的'); await enter();
    await page.waitForFunction(() => document.querySelector('#input').value === '没发出的');
    await until(page, 't1', '没发出的');
    // 不确定：输入框是空的，存着的留着。
    await page.evaluate(() => { demo.flags.delivery = 'uncertain'; });
    await enter();
    await page.getByText('未确认是否发出').waitFor();
    assert.equal(await page.inputValue('#input'), '');
    await page.waitForTimeout(200);
    assert.equal((await kept(page)).t1.text, '没发出的');
    // 正式记录里看到了，就删。
    await page.evaluate(() => demo.patch('t1', { ops: [{ op: 'upsert', message: { id: 'seen', role: 'user', state: 'done', blocks: [{ id: 'p', type: 'plain', text: '没发出的' }] } }] }));
    await until(page, 't1', '');
  });

  test('草稿 3：图片不留要说明；换项目带着走，那边有的不覆盖', async ({ page, shot }) => {
    await restart(page, { t1: { text: '看看这两张', files: 2 }, 'new:sand': { text: '沙盘那边写过的' } });
    await go(page, 't1', '缺测');
    await page.getByText('2 张图片没有保留').waitFor();
    assert.equal(await page.inputValue('#input'), '看看这两张');
    await shot('N2 图片没有保留');
    await go(page, 's4', '导出');
    await go(page, 't1', '缺测');
    assert.equal(await page.getByText('没有保留').count(), 0, '只说一次');
    await page.evaluate(() => demo.emit('app.command', { command: 'new', id: 'seat' }));
    await page.locator('.start #input:enabled').waitFor();
    await page.fill('#input', '写到一半');
    const project = async (id) => { await page.click('[data-key=pick-project]'); await page.click(`#pop [data-id="${id}"]`); await page.waitForFunction((name) => document.querySelector('[data-key=pick-project]').innerText.includes(name), await page.evaluate(async (x) => (await import('app/js/store.js')).store.project(x).name, id)); };
    await project('recipe');
    assert.equal(await page.inputValue('#input'), '写到一半');
    await until(page, 'new:recipe', '写到一半');
    await until(page, 'new:seat', '');
    await project('sand');
    assert.equal(await page.inputValue('#input'), '沙盘那边写过的');
    await project('recipe');
    assert.equal(await page.inputValue('#input'), '写到一半');
  });

  test('草稿 4：退出前补写；别的窗口发走了这里也清掉，自己写着的不动', async ({ page }) => {
    await go(page, 't1', '缺测');
    await page.fill('#input', '刚写就退出');
    await page.evaluate(() => demo.emit('app.closing', {}));
    await page.waitForFunction(() => demo.log.some(([k]) => k === 'closeReady'), undefined, { timeout: 500 });
    assert.equal((await kept(page)).t1.text, '刚写就退出');
    assert.deepEqual(await page.evaluate(() => demo.log.filter(([k]) => k === 'draft' || k === 'closeReady').map(([k]) => k)), ['draft', 'closeReady']);
    await page.evaluate(() => demo.emit('draft.changed', { sessionId: 't1', text: '刚写就退出，又补一句' }));
    assert.equal(await page.inputValue('#input'), '刚写就退出，又补一句');
    await page.evaluate(() => demo.emit('draft.changed', { sessionId: 't1', text: '' }));
    assert.equal(await page.inputValue('#input'), '');
    await page.fill('#input', '这边自己写的');
    await page.evaluate(() => demo.emit('draft.changed', { sessionId: 't1', text: '那边的' }));
    assert.equal(await page.inputValue('#input'), '这边自己写的');
    // 读得慢，期间已经开始写了：以新写的为准。
    await restart(page, { t1: { text: '旧的' } });
    await page.evaluate(() => { demo.flags.draftLag = 2000; });
    await go(page, 't1', '缺测');
    await page.fill('#input', '新的');
    await page.waitForTimeout(2200);
    assert.equal(await page.inputValue('#input'), '新的');
    await until(page, 't1', '新的');
  });

  test('草稿 6：上次不确定的，重开后先核对对话，已经有了就不放回', async ({ page, shot }) => {
    const plain = (text) => [{ id: 'p', type: 'plain', text }];
    const add = (list) => page.evaluate((l) => { const r = demo.records.get('t1'); r.messages.push(...l); }, list);
    const warn = page.locator('#dockNote', { hasText: '这条上次未确认是否发出，发送前请先看一眼对话' });
    const value = () => page.inputValue('#input');
    const gone = () => page.waitForFunction(() => !demo.drafts.has('t1'));
    await go(page, 't1', '缺测'); await idle(page, 't1');
    await page.evaluate(() => { demo.flags.delivery = 'uncertain'; });
    const from = Date.now();
    await page.fill('#input', '可能发出去了'); await page.press('#input', 'Enter');
    await page.getByText('未确认是否发出').waitFor();
    const { unsure } = (await kept(page)).t1;
    assert.ok(unsure.at >= from && unsure.at <= Date.now() && unsure.images === 0 && unsure.after, JSON.stringify(unsure));

    // 对话里没有：放回并说明，不自动发；再重开还记得；改过字就是普通草稿。
    for (let i = 0; i < 2; i++) {
      await restart(page); await go(page, 't1', '缺测');
      await warn.waitFor();
      assert.equal(await value(), '可能发出去了');
      assert.deepEqual((await kept(page)).t1.unsure, unsure);
    }
    await shot('N3 上次不确定');
    assert.equal(await page.evaluate(() => demo.log.filter(([k]) => k === 'written' || k === 'how').length), 0);
    await page.fill('#input', '可能发出去了，改过'); await until(page, 't1', '可能发出去了，改过');
    assert.equal((await kept(page)).t1.unsure, undefined);

    // 已经在对话里：不放回，存着的也删掉。隔着好几页也找得到。
    const back = { t1: { text: '可能发出去了', unsure } };
    for (const later of [0, 90]) {
      await restart(page, back);
      await add([{ id: 'real', role: 'user', state: 'done', blocks: plain('可能发出去了') }, ...Array.from({ length: later }, (_, i) => ({ id: `more${i}`, role: 'assistant', state: 'done', blocks: [{ id: 't', type: 'text', md: `后来的第 ${i} 条` }] }))]);
      await page.click('.agent[data-id=t1]'); await page.locator('#input:enabled').waitFor();
      await gone();
      assert.equal(await value(), ''); assert.equal(await warn.count(), 0);
    }
    // 更早的同一句不算。
    await restart(page, back);
    await page.evaluate((b) => { const r = demo.records.get('t1'); r.messages.unshift({ id: 'old', role: 'user', state: 'done', blocks: b }); }, plain('可能发出去了'));
    await go(page, 't1', '缺测'); await warn.waitFor();

    // 没有编号，或记录被重写过、编号对不上：只认时间；没有时间就算核对不了，草稿不删。
    const shot1 = [{ id: 'a0', type: 'image', name: '图' }, ...plain('可能发出去了')];
    for (const after of ['不在了', undefined]) for (const [ts, found] of [[unsure.at + 500, true], [unsure.at - 60000, false], [undefined, false]]) {
      await restart(page, { t1: { text: '可能发出去了', files: 1, unsure: { at: unsure.at, images: 1, ...(after ? { after } : {}) } } });
      await add([{ id: 'real', role: 'user', state: 'done', blocks: shot1, ...(ts ? { ts } : {}) }]);
      await page.click('.agent[data-id=t1]'); await page.locator('#input:enabled').waitFor();
      if (found) { await gone(); assert.equal(await value(), ''); } else { await warn.waitFor(); assert.match(await page.innerText('#dockNote'), /1 张图片没有保留/); assert.equal(await value(), '可能发出去了'); }
    }
  });

  test('草稿 7：还没有结果就退出，算不确定；新会话的第一句也一样', async ({ page }) => {
    await go(page, 't1', '缺测'); await idle(page, 't1');
    await page.evaluate(() => { demo.flags.mute = true; });
    await page.fill('#input', '刚点发送就退出'); await page.press('#input', 'Enter');
    await page.locator('.msg.user', { hasText: '刚点发送就退出' }).waitFor();
    await page.evaluate(() => demo.emit('app.closing', {}));
    await page.waitForFunction(() => demo.drafts.get('t1')?.unsure?.at);
    await restart(page); await go(page, 't1', '缺测');
    await page.getByText('这条上次未确认是否发出').waitFor();
    assert.equal(await page.inputValue('#input'), '刚点发送就退出');

    await page.evaluate(() => { demo.flags.firstFail = { code: 'start_unknown', hidden: true }; });
    await page.click('#newBtn'); await page.locator('.start #input:enabled').waitFor();
    await page.fill('#input', '新开一个'); await page.click('#send');
    await page.locator('#dockNote', { hasText: '不要重复发送' }).waitFor();
    await page.waitForFunction(() => [...demo.drafts].some(([k, d]) => k.startsWith('new:') && d.unsure));
    await restart(page); await go(page, 't1', '缺测'); await page.click('#newBtn');
    await page.getByText('发送前请先看一眼最近的会话').waitFor();
    assert.equal(await page.inputValue('.start #input'), '新开一个');
  });

  test('草稿 5：宿主不支持时什么都不存', async ({ page }) => {
    await go(page, 't1', '缺测');
    await page.fill('#input', '只在这次有');
    await page.waitForTimeout(1300);
    assert.deepEqual(await writes(page), []);
    await go(page, 's4', '导出'); await go(page, 't1', '缺测');
    assert.equal(await page.inputValue('#input'), '只在这次有');
  }, { without: 'drafts' });
}
