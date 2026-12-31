// 输入框上方的排队列表。由 run.mjs 载入。
import assert from 'node:assert/strict';

export function queueCases(test) {
  const asked = (page, kind) => page.evaluate((k) => demo.log.filter(([n]) => n === k).map((x) => x.slice(1)), kind);
  const texts = (page) => page.evaluate(() => [...document.querySelectorAll('.queue:not(.unsent) .queue-row')].map((r) => r.querySelector('textarea')?.value ?? r.querySelector('.cut').textContent));
  const row = (page, text) => page.locator('.queue-row', { hasText: text });
  /** 让会话一直在运行，队列由用例控制。 */
  const line = async (page, list, extra = {}) => {
    await page.click('.agent[data-id=t1]');
    await page.locator('#rows .msg', { hasText: '缺测' }).first().waitFor();
    await page.evaluate(([texts, more]) => demo.patch('t1', { state: 'running', queue: texts.map((text, i) => ({ id: `q${i}`, clientId: `c${i}`, text, delivery: 'queue', removable: true, editable: true, movable: true, resumable: false, ...more })) }), [list, extra]);
    await page.waitForFunction((n) => document.querySelectorAll('.queue-row').length === n, list.length);
  };
  const settle = (page, ms) => page.evaluate(async (t) => { (await import('app/js/chat/live.js')).SETTLE.ms = t; }, ms);

  test('排队 1：别处排的也能看到，上下移，到头不给按钮，焦点跟着走', async ({ page, shot }) => {
    await line(page, ['先查北站', '再查南站', '最后写结论']);
    await shot('I1 排队');
    assert.equal(await row(page, '先查北站').locator('[data-do=queue-up]').count(), 0);
    assert.equal(await row(page, '最后写结论').locator('[data-do=queue-down]').count(), 0);
    await row(page, '最后写结论').locator('[data-do=queue-up]').focus();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.querySelectorAll('.queue-row .cut')[1].textContent === '最后写结论');
    await page.waitForFunction(() => document.activeElement.dataset.key === 'q-up-q2');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.querySelectorAll('.queue-row .cut')[0].textContent === '最后写结论');
    await page.waitForFunction(() => document.activeElement.dataset.key === 'q-down-q2');
    assert.deepEqual(await asked(page, 'queue.move'), [['q2', 1], ['q2', 0]]);
    assert.deepEqual(await texts(page), ['最后写结论', '先查北站', '再查南站']);
    // 没成功就不改显示。
    await page.evaluate(() => { demo.flags.queueFail = 'conflict'; });
    await row(page, '再查南站').locator('[data-do=queue-up]').click();
    await page.locator('#dockNote').getByText('队列刚变了，请再点一次', { exact: true }).waitFor();
    assert.deepEqual(await asked(page, 'queue.move'), [['q2', 1], ['q2', 0]], '不自动重排');
    assert.deepEqual(await texts(page), ['最后写结论', '先查北站', '再查南站']);
    // 不能动的就没有按钮。
    await page.evaluate(() => demo.patch('t1', { queue: demo.records.get('t1').queue.map((q, i) => (i ? q : { ...q, removable: false, editable: false, movable: false })) }));
    await page.waitForFunction(() => !document.querySelector('.queue-row').querySelector('button'));
    assert.equal(await row(page, '先查北站').locator('[data-do=queue-up]').count(), 0, '前面那条动不了，就不能越过它');
  });

  test('排队 2：就地修改，回车保存，Esc 取消，组字时不保存，列表变了不丢字', async ({ page, shot }) => {
    await line(page, ['先查北站', '再查南站']);
    const area = page.locator('.queue-row textarea');
    await row(page, '再查南站').locator('[data-do=queue-edit]').click();
    assert.equal(await area.inputValue(), '再查南站');
    await page.keyboard.type('和东站');
    await shot('I2 修改');
    // 别的条目变了，正在写的字、光标都还在。
    await page.evaluate(() => demo.patch('t1', { queue: demo.records.get('t1').queue.slice(1) }));
    await page.waitForFunction(() => document.querySelectorAll('.queue-row').length === 1);
    assert.equal(await area.inputValue(), '再查南站和东站');
    await page.keyboard.type('，都要');
    await area.evaluate((n) => { n.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true })); n.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, isComposing: true })); n.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true })); });
    await page.waitForTimeout(250);
    assert.equal((await asked(page, 'queue.edit')).length, 0);
    await page.keyboard.press('Shift+Enter'); await page.keyboard.type('第二行');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => !document.querySelector('.queue-row textarea'));
    assert.deepEqual(await asked(page, 'queue.edit'), [['q1', '再查南站和东站，都要\n第二行']]);
    await page.waitForFunction(() => document.activeElement.dataset.key === 'q-edit-q1');
    // 取消不改；空的不能存。
    await page.keyboard.press('Enter'); await page.keyboard.type('不要'); await page.keyboard.press('Escape');
    assert.deepEqual(await texts(page), ['再查南站和东站，都要\n第二行']);
    await page.locator('[data-do=queue-edit]').click(); await area.fill('  '); await area.press('Enter');
    await page.getByText('内容不能是空的').waitFor();
    await page.keyboard.press('Escape');
    assert.equal((await asked(page, 'queue.edit')).length, 1);
    // 撤回放回来的是改过的内容。
    await page.locator('[data-do=queue-undo]').click();
    await page.waitForFunction(() => !document.querySelector('.queue-row'));
    assert.equal(await page.inputValue('#input'), '再查南站和东站，都要\n第二行');
  });

  test('排队竞争：原条目被别处修改，不覆盖新版本；撤回已处理项显示真实原因', async ({ page }) => {
    await line(page, ['先查北站', '再查南站']);
    await row(page, '再查南站').locator('[data-do=queue-edit]').click();
    await page.locator('.queue-row textarea').fill('我改的');
    await page.evaluate(() => demo.patch('t1', { queue: demo.records.get('t1').queue.map((q, i) => i ? { ...q, text: '另一窗口改的' } : q) }));
    await page.locator('#dockNote').getByText('这条消息已被修改。你改好的文字放回了输入框。').waitFor();
    assert.deepEqual(await texts(page), ['先查北站', '另一窗口改的']);
    assert.equal(await page.inputValue('#input'), '我改的');
    assert.deepEqual(await asked(page, 'queue.edit'), []);
    await page.evaluate(() => {
      document.querySelector('[data-do=queue-undo]').click();
      demo.patch('t1', { queue: demo.records.get('t1').queue.slice(1) });
    });
    await page.locator('#dockNote').getByText('这条已经开始处理，不能再改了。', { exact: true }).waitFor();
    assert.deepEqual(await texts(page), ['另一窗口改的']);
    assert.equal(await page.inputValue('#input'), '我改的');
  });

  test('排队 3：改到一半轮到它发了，改好的字放回输入框', async ({ page }) => {
    await line(page, ['先查北站', '再查南站']);
    await row(page, '先查北站').locator('[data-do=queue-edit]').click();
    await page.keyboard.type('的水位');
    await page.evaluate(() => demo.patch('t1', { queue: demo.records.get('t1').queue.slice(1) }));
    await page.getByText('修改没有生效').waitFor();
    assert.equal(await page.inputValue('#input'), '先查北站的水位');
    // 保存时宿主说已经开始了，也一样。
    await page.fill('#input', '');
    await row(page, '再查南站').locator('[data-do=queue-edit]').click();
    await page.keyboard.type('的水位');
    await page.evaluate(() => { demo.flags.queueFail = 'queue_gone'; });
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.querySelector('#input').value === '再查南站的水位');
  });

  test('排队 4：暂停说清原因，点了继续才接着发', async ({ page, shot }) => {
    await line(page, ['先查北站', '再查南站']);
    await page.evaluate(() => demo.patch('t1', { state: 'idle' }));
    for (const [reason, text, term] of [['manual_input', '你在终端里输入过内容', 1], ['source_error', '上一轮出错了', 0], ['quota', '额度用完了', 0], ['uncertain', '不确定上一条有没有发出', 1], ['没见过的', '排队暂停了', 1], ['constructor', '排队暂停了', 1]]) {
      await page.evaluate((r) => demo.pause('t1', r), reason);
      await page.locator('.queue-why', { hasText: text }).waitFor();
      assert.equal(await page.locator('.queue-why').getByText('去终端看').count(), term, reason);
      assert.equal(await page.locator('[data-do=queue-resume]').count(), 1);
    }
    await page.evaluate(() => demo.pause('t1', 'quota'));
    await page.locator('.queue-why', { hasText: '额度用完了' }).waitFor();
    assert.equal(await page.locator('.queue-row').getByText('排队中').count(), 0, '已经暂停就不说排队中');
    await shot('I3 暂停');
    // 还是不行：说清楚，仍然暂停。
    await page.evaluate(() => { demo.flags.queueFail = 'blocked'; });
    await page.click('[data-do=queue-resume]');
    await page.getByText('它还在等你确认，先处理确认再继续').waitFor();
    assert.equal(await page.locator('.queue-row').count(), 2);
    await page.evaluate(() => { demo.flags.queueFail = null; });
    await page.locator('[data-do=queue-resume]').evaluate((b) => { b.click(); b.click(); });
    await page.locator('.msg.user', { hasText: '先查北站' }).waitFor();
    assert.deepEqual(await asked(page, 'queue.resume'), [['q0']]);
    await page.waitForFunction(() => !document.querySelector('.queue-why'));
    // 宿主没给 resumable 就没有“继续”。
    await page.evaluate(() => demo.patch('t1', { queue: [{ id: 'z', clientId: 'z', text: '等着', delivery: 'queue', removable: true, pausedReason: 'unavailable', resumable: false }] }));
    await page.locator('.queue-why', { hasText: '后台没有响应' }).waitFor();
    assert.equal(await page.locator('[data-do=queue-resume]').count(), 0);
  });

  test('排队 5：后台重启后没发出的说清楚，能放回；已经发出的不误报', async ({ page, shot }) => {
    await settle(page, 400);
    await line(page, ['已经发出的', '没有发出的甲', '没有发出的乙']);
    const reopen = async (change) => {
      await page.click('.agent[data-id=s4]');
      await page.waitForFunction(() => !document.querySelector('.queue-row'));
      await page.evaluate(change);
      await page.click('.agent[data-id=t1]');
      await page.locator('#rows .msg', { hasText: '缺测' }).first().waitFor();
    };
    // 离开一下再回来，队列还在：什么也不提示。
    await reopen(() => {});
    await page.waitForTimeout(600);
    assert.equal(await page.locator('.queue.unsent').count(), 0);
    assert.equal((await texts(page)).length, 3);
    await reopen(() => { const r = demo.records.get('t1'); r.queue = []; r.session.state = 'idle'; r.messages.push({ id: 'done0', role: 'user', state: 'done', blocks: [{ id: 'p', type: 'plain', text: '已经发出的' }] }); });
    await page.locator('.queue.unsent', { hasText: '这 2 条没有发出' }).waitFor();
    assert.equal(await page.locator('.queue.unsent .queue-row', { hasText: '已经发出的' }).count(), 0);
    await shot('I4 没有发出');
    assert.equal((await asked(page, 'send')).length, 0, '不自动重发');
    // 晚到的正式记录说明其实发出了，提示跟着去掉。
    await page.evaluate(() => demo.patch('t1', { ops: [{ op: 'upsert', message: { id: 'late', role: 'user', state: 'done', blocks: [{ id: 'p', type: 'plain', text: '没有发出的甲' }] } }] }));
    await page.locator('.queue.unsent', { hasText: '这 1 条没有发出' }).waitFor();
    await page.click('[data-do=queue-back]');
    assert.equal(await page.inputValue('#input'), '没有发出的乙');
    await page.waitForFunction(() => !document.querySelector('.queue.unsent'));
  });

  /** 刚发出去，会话状态还停在上一轮：真机上有一两秒。 */
  const lagging = async (page, ms) => {
    await page.evaluate((lag) => { const r = demo.records.get('t1'); demo.flags.lag = lag; demo.patch('t1', { state: 'done', controls: { ...r.controls, can: { ...r.controls.can, queue: true, steer: true, attach: true } } }); }, ms);
    await page.click('.agent[data-id=t1]');
    await page.locator('#rows .msg', { hasText: '缺测' }).first().waitFor();
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '发送');
  };
  const sendOne = async (page, text) => { await page.fill('#input', text); await page.waitForFunction(() => !document.querySelector('#send').disabled); await page.press('#input', 'Enter'); };
  const said = (page) => page.evaluate(() => demo.records.get('t1').messages.filter((m) => m.role === 'user').map((m) => m.blocks.map((b) => b.text).join('')));

  test('连发 1：马上接着发三条，一条直发两条排队，按序各一次', async ({ page, shot }) => {
    await lagging(page, 1800);
    for (const text of ['桃子', '李子', '杏子']) await sendOne(page, text);
    await page.waitForFunction(() => document.querySelectorAll('.queue-row').length === 2);
    assert.equal(await page.getAttribute('#send', 'aria-label'), '排队');
    await shot('M1 马上接着发');
    assert.deepEqual(await texts(page), ['李子', '杏子']);
    assert.equal(await page.getByText('未发出').count(), 0);
    assert.equal(await page.innerText('#dockNote'), '');
    assert.deepEqual((await asked(page, 'written')).flat(), ['桃子']);
    await page.waitForFunction(() => demo.records.get('t1').messages.filter((m) => m.role === 'user').length >= 3 && !demo.records.get('t1').queue.length && document.querySelectorAll('.queue-row').length === 0, undefined, { timeout: 15000 });
    assert.deepEqual((await said(page)).slice(-3), ['桃子', '李子', '杏子']);
    // 页面自己的记录里也各只有一条，没有多出来的本地副本。
    const mine = await page.evaluate(async () => (await import('app/js/chat/transcript.js')).Transcript.of('t1').messages.filter((m) => m.role === 'user').map((m) => [m.blocks.map((b) => b.text).join(''), Boolean(m.local)]));
    assert.deepEqual(mine.slice(-3), [['桃子', false], ['李子', false], ['杏子', false]]);
    assert.equal(mine.filter(([, local]) => local).length, 0);
  });

  test('连发 2：被告知正在忙就自动改排队，换新编号，只试一次；不确定的不改', async ({ page }) => {
    await lagging(page, 0);
    const busy = (value) => page.evaluate((v) => { demo.records.get('t1').late = v; }, value);
    await busy(true);
    await sendOne(page, '草莓');
    await page.locator('.queue-row', { hasText: '草莓' }).waitFor();
    await page.waitForFunction(() => !document.querySelector('.queue-row')?.innerText.includes('正在发送'));
    assert.equal(await page.locator('#rows .msg', { hasText: '草莓' }).count(), 0, '不再另外留一条');
    assert.equal(await page.innerText('#dockNote'), '');
    // 改排队也没成：说清楚，文字放回，不再试。
    await page.evaluate(() => { demo.patch('t1', { queue: [] }); demo.flags.refuse = { code: 'agent_working', keep: true }; demo.log.length = 0; });
    await page.waitForFunction(() => !document.querySelector('.queue-row'));
    await sendOne(page, '蓝莓');
    await page.getByText('它正在处理上一件事').waitFor();
    assert.equal(await page.inputValue('#input'), '蓝莓');
    assert.equal((await asked(page, 'refused')).length, 2);
    // 别的原因不自动改。
    for (const code of ['conflict', 'busy', 'status_unknown']) {
      await page.evaluate((c) => { demo.flags.refuse = { code: c }; demo.log.length = 0; }, code);
      await sendOne(page, '蓝莓');
      await page.waitForFunction(() => document.querySelector('#input').value === '蓝莓' && document.querySelector('#dockNote').innerText);
      assert.equal((await asked(page, 'refused')).length, 1, code);
      assert.equal(await page.locator('.queue-row').count(), 0, code);
    }
    // 不确定有没有写进去：绝不改成排队。
    await page.evaluate(() => { demo.flags.delivery = 'uncertain'; demo.log.length = 0; });
    await sendOne(page, '葡萄');
    await page.getByText('未确认是否发出').waitFor();
    assert.equal((await asked(page, 'send')).length, 1);
    assert.equal(await page.locator('.queue-row').count(), 0);
  });

  test('连发 3：带附件的不自动排；排满 8 条说清楚；一直没开始就恢复', async ({ page }) => {
    await page.evaluate(async () => { (await import('app/js/chat/transcript.js')).WAIT.turn = 1200; });
    await lagging(page, 60000);
    await sendOne(page, '桃子');
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '排队');
    await page.evaluate(async () => { const { draftOf } = await import('app/js/chat/drafts.js'); draftOf('t1').files.push({ id: 'f1', name: '图.png', mime: 'image/png', size: 9 }); });
    await page.fill('#input', '看图'); await page.press('#input', 'Enter');
    await page.getByText('带附件的消息不能排队').waitFor();
    assert.equal(await page.inputValue('#input'), '看图');
    // 答得太快、没赶上“运行中”：看到回答写完就恢复。
    await page.evaluate(async () => { (await import('app/js/chat/transcript.js')).WAIT.turn = 60000; const r = demo.records.get('t1'); r.late = false; demo.flags.lag = 60000; });
    await page.fill('#input', ''); await page.evaluate(async () => { const { draftOf } = await import('app/js/chat/drafts.js'); draftOf('t1').files.length = 0; });
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '发送');
    await sendOne(page, '橙子');
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '排队');
    await page.evaluate(() => { demo.records.get('t1').late = false; demo.patch('t1', { ops: [{ op: 'upsert', message: { id: 'fast', role: 'assistant', state: 'done', blocks: [{ id: 'x', type: 'text', md: '橙子' }] } }] }); });
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '发送');
    // 过了一阵还没开始，就不再当它在运行。
    await page.evaluate(async () => { (await import('app/js/chat/transcript.js')).WAIT.turn = 1200; });
    await sendOne(page, '橘子');
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '排队');
    await page.evaluate(async () => { const { draftOf } = await import('app/js/chat/drafts.js'); draftOf('t1').files.push({ id: 'f1', name: '图.png', mime: 'image/png', size: 9 }); });
    await page.fill('#input', '看图');
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '发送');
    // 这时带附件发出去，被告知在忙：照旧提示，不自动排。
    await page.evaluate(() => { demo.log.length = 0; demo.flags.refuse = { code: 'agent_working' }; });
    await page.press('#input', 'Enter');
    await page.getByText('它正在处理上一件事').waitFor();
    assert.equal((await asked(page, 'refused')).length, 1);
    assert.equal(await page.locator('.queue-row').count(), 0);
    await page.evaluate(async () => { const { draftOf } = await import('app/js/chat/drafts.js'); draftOf('t1').files.length = 0; });
    await page.evaluate(() => { demo.patch('t1', { state: 'running', queue: Array.from({ length: 8 }, (_, i) => ({ id: `q${i}`, clientId: `z${i}`, text: `第 ${i + 1} 条`, delivery: 'queue', removable: true })) }); demo.flags.refuse = { code: 'conflict' }; });
    await sendOne(page, '第九条');
    await page.getByText('排队已满 8 条').waitFor();
    assert.equal(await page.inputValue('#input'), '第九条');
  });

  test('第一条没发出：宿主说了是哪个窗格才给“打开终端”，去了再回来草稿还在', async ({ page, shot }) => {
    const start = async (fail) => {
      await page.evaluate((f) => { demo.flags.firstFail = f; }, fail);
      await page.click('#newBtn');
      await page.locator('.start').waitFor();
      await page.fill('#input', '看看这张图'); await page.press('#input', 'Enter');
      await page.locator('#dockNote .dock-note').waitFor();
    };
    await start({ code: 'timeout', hidden: true });
    assert.equal(await page.getByRole('button', { name: '打开终端' }).count(), 0, '没给编号就不猜');
    await start({ code: 'timeout' });
    await page.locator('#dockNote').getByRole('button', { name: '打开终端' }).waitFor();
    await shot('M2 打开新窗格的终端');
    const id = await page.evaluate(() => [...demo.records.keys()].at(-1));
    await page.locator('#dockNote').getByRole('button', { name: '打开终端' }).click();
    await page.locator('#term').waitFor();
    assert.equal(await page.evaluate(() => document.querySelector('.agent[aria-current]')?.dataset.id), id);
    await page.click('#newBtn');
    await page.locator('.start').waitFor();
    assert.match(await page.inputValue('#input'), /看看这张图/);
  });
}
