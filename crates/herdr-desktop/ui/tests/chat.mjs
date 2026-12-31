// 输入框、控制项、排队、确认、提示、补全和附件的检查。由 run.mjs 载入。
import assert from 'node:assert/strict';

const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

// 只实现够用的原生宿主：附件地址只能取一次，用来确认页面自己留住了缩略图。
function onceHost() {
  const row = (id) => ({ id, title: id, source: 'pi', projectId: 'p', live: true, state: 'idle', updatedAt: 1 });
  window.sent = [];
  let used = 0;
  const Native = window.Image;
  // app-file: 在浏览器里打不开，用同样“第二次就失败”的数据地址代替。
  Object.defineProperty(window, 'Image', { value: function () {
    const image = new Native();
    Object.defineProperty(image, 'src', { set(v) { image.setAttribute('src', v.startsWith('app-file:') ? (used++ ? 'data:image/png;base64,AAAA' : `data:image/png;base64,${window.PNG}`) : v); }, get: () => image.getAttribute('src') });
    return image;
  } });
  window.fetches = () => used;
  window.webkit = { messageHandlers: { host: { async postMessage({ method, params }) {
    const ok = (result) => ({ ok: true, result });
    if (method === 'app.init') return ok({ prefs: { lastSession: 'one' }, sources: [{ id: 'pi', name: 'Pi' }], tags: [{ id: 't', name: '测试', color: '#778899' }], projects: [{ id: 'p', name: '测试', tagId: 't', path: '/tmp' }], agents: [row('one'), row('two')], capabilities: { submit: true, attachments: true } });
    if (method === 'session.open') return ok({ session: row(params.sessionId), binding: 'b', seq: 0, messages: [], controls: { can: { attach: true } } });
    if (method === 'attachments.pick') return ok({ files: [{ id: 'f1', name: '图.png', url: 'app-file://once/1' }] });
    if (method === 'session.send') { window.sent.push(params); return ok({ status: 'written' }); }
    if (method === 'history.list') return ok({ items: [] });
    return ok({});
  } } } };
}

// 附件要宿主和这个会话都支持。新建页的能力读取失败、会话没给能力时都不开放。
function halfHost() {
  const row = (id) => ({ id, title: id, source: 'pi', projectId: 'p', live: true, state: 'idle', updatedAt: 1 });
  const CAN = { yes: { can: { attach: true } }, no: { can: { attach: false } } };
  window.webkit = { messageHandlers: { host: { async postMessage({ method, params }) {
    const ok = (result) => ({ ok: true, result });
    if (method === 'app.init') return ok({ prefs: { lastSession: 'yes' }, sources: [{ id: 'pi', name: 'Pi' }, { id: 'codex', name: 'Codex' }], tags: [{ id: 't', name: '测试', color: '#778899' }], projects: [{ id: 'p', name: '测试', tagId: 't', path: '/tmp' }], agents: [row('yes'), row('no'), row('none')], capabilities: { submit: true, create: true, attachments: true, newControls: true } });
    if (method === 'session.open') return ok({ session: row(params.sessionId), binding: 'b', seq: 0, messages: [], controls: CAN[params.sessionId] });
    if (method === 'source.controls') return params.source === 'pi' ? { ok: false, error: { code: 'unavailable' } } : ok(CAN.yes);
    if (method === 'history.list') return ok({ items: [] });
    return ok({});
  } } } };
}

export function chatCases(test, { ready, atEnd }) {
  test('附件开关：宿主和会话都支持才开放，读不到能力就不开放', async ({ page }) => {
    const open = () => page.evaluate(async () => { document.querySelector('#plus')?.click(); await new Promise(requestAnimationFrame); const on = Boolean(document.querySelector('#pop:not([hidden]) [data-do=attach]')); document.querySelector('#pop:not([hidden])') && document.querySelector('#plus').click(); return on; });
    assert.equal(await open(), true);
    for (const id of ['no', 'none']) {
      await page.click(`.agent[data-id=${id}]`);
      await page.locator('#input:enabled').waitFor();
      assert.equal(await open(), false, id);
    }
    await page.click('#newBtn');
    await page.click('[data-key=ag-pi]');
    await page.waitForTimeout(60);
    assert.equal(await open(), false, '读取失败');
    await page.click('[data-key=ag-codex]');
    await page.waitForTimeout(60);
    assert.equal(await open(), true, '读到支持');
  }, { init: [halfHost, PNG] });

  const log = (page, kind) => page.evaluate((k) => demo.log.filter(([n]) => n === k), kind);
  const go = async (page, id, text) => { await page.click(`.agent[data-id=${id}]`); await ready(page, text); };
  const tide = (page) => go(page, 't1', '缺测的时段');
  const run = async (page) => { await tide(page); await page.fill('#input', '再查一遍'); await page.press('#input', 'Enter'); await page.locator('#stop').waitFor(); };

  test('确认：说清命令和目录，选项照搬，允许后继续并跟到底部', async ({ page, shot }) => {
    const card = page.locator('.ask.live');
    await card.waitFor();
    assert.equal(await page.locator('#rows .ask').count(), 0, '记录里不再重复一张');
    assert.match(await card.innerText(), /想运行一条命令[\s\S]*seat-booking[\s\S]*manage\.py migrate/);
    assert.deepEqual(await card.locator('.do button').allInnerTexts(), ['允许', '这类都允许', '拒绝']);
    assert.match(await page.textContent('#dockSay'), /等待确认：想运行一条命令/);
    assert.ok(await page.locator('#sendGroup').isHidden(), '等确认时不能发送');
    await shot('A1 确认命令');
    await card.getByText('允许', { exact: true }).click();
    await page.waitForFunction(() => !document.querySelector('.ask'));
    assert.deepEqual((await log(page, 'answer'))[0], ['answer', 'p-run', ['y'], '']);
    await page.waitForFunction(() => document.querySelector('#log .diagram img'), null, { timeout: 15000 });
    await page.waitForFunction(() => !document.querySelector('#now .now'));
    assert.ok(await atEnd(page), '一直跟随到底部');
  });

  test('确认：认不全选项时只引导去终端', async ({ page }) => {
    await page.evaluate(() => demo.patch('s1', { prompt: null }));
    await page.waitForFunction(() => document.querySelector('#rows .ask button'));
    assert.deepEqual(await page.locator('.ask button').allInnerTexts(), ['去终端确认']);
    assert.match(await page.innerText('#dockNote'), /它在等你确认/);
    await page.click('.ask button');
    await page.waitForFunction(() => document.querySelector('#term')?.textContent.includes('是否继续'));
    await page.click('[data-act=allow]');
    await page.click('#bar [data-id=chat]');
    await page.waitForFunction(() => !document.querySelector('.ask'));
    await page.locator('#now .now').waitFor();
  });

  test('确认：改动全文可展开，画面变了不算选上，数字键只在卡片里有效', async ({ page, shot }) => {
    await page.click('[data-act=diff]');
    await page.locator('#askHead', { hasText: '想修改 booking/services.py' }).waitFor();
    assert.ok(await page.locator('.ask-body.fold').isVisible());
    await page.click('[data-do=ask-more]');
    assert.equal(await page.locator('.ask-body.fold').count(), 0);
    assert.ok(await page.locator('.ask-body .p').count() > 3);
    await shot('A2 确认改动');
    await page.fill('#input', '1');
    assert.equal((await log(page, 'answer')).length, 0);
    await page.fill('#askText', '先补测试');
    await page.evaluate(() => { const e = new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true }); document.querySelector('#askText').dispatchEvent(e); });
    assert.equal((await log(page, 'answer')).length, 0, '组字时回车不提交');
    await page.evaluate(() => { demo.flags.promptMoved = true; demo.ask('run'); });
    await page.locator('#askHead', { hasText: '想运行一条命令' }).waitFor();
    await page.focus('.ask [data-key=ask-0]');
    await page.keyboard.press('1');
    await page.locator('#askHead', { hasText: '想修改 booking/services.py' }).waitFor();
    assert.equal(await page.locator('#now .now').count(), 0, '没有当成已允许');
  });

  const answers = async (page) => (await log(page, 'answer')).map((x) => x.slice(2));

  test('确认 4：写好的话跟着对应的选项一起送出，选别的不带', async ({ page }) => {
    await page.evaluate(() => { demo.ask('edit'); demo.flags.answer = 'internal'; });
    await page.locator('#askHead', { hasText: '想修改' }).waitFor();
    await page.fill('#askText', '先补测试');
    const answered = async (n) => { await page.waitForFunction((k) => demo.log.filter(([x]) => x === 'answer').length === k, n); await page.locator('.ask-state .bad').waitFor(); };
    await page.locator('.ask-opt', { hasText: '不允许' }).click(); await answered(1);
    await page.click('#askSend'); await answered(2);
    await page.locator('.ask-opt', { hasText: '允许这次修改' }).click(); await answered(3);
    assert.deepEqual(await answers(page), [[['n'], '先补测试'], [['n'], '先补测试'], [['y'], '']]);
    // 没写字也能直接选那一项。
    await page.fill('#askText', '');
    await page.locator('.ask-opt', { hasText: '不允许' }).click(); await answered(4);
    assert.deepEqual((await answers(page)).at(-1), [['n'], '']);
  });

  test('确认 5：会放宽权限的先问一次，确认框变了就不算', async ({ page, shot }) => {
    const wide = page.locator('.ask .do button', { hasText: '这类都允许' });
    await wide.click();
    await page.locator('#ask li', { hasText: '这类都允许' }).waitFor();
    assert.equal(await page.evaluate(() => document.activeElement.value), 'no', '默认停在取消上');
    await shot('K1 放宽权限先问');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => !document.querySelector('#ask'));
    assert.equal((await answers(page)).length, 0);
    await wide.click();
    await page.locator('#ask').waitFor();
    await page.evaluate(() => demo.ask('edit'));
    await page.locator('#askHead', { hasText: '想修改' }).waitFor();
    await page.click('#ask [value=yes]');
    await page.getByText('确认框已经变了，刚才没有选上').waitFor();
    assert.equal((await answers(page)).length, 0);
    await page.evaluate(() => demo.ask('run'));
    await wide.click(); await page.click('#ask [value=yes]');
    await page.waitForFunction(() => !document.querySelector('.ask.live'));
    assert.deepEqual(await answers(page), [[['a'], '', 'confirm']]);
  });

  test('确认 6：能取消的给取消；不能的不出现', async ({ page }) => {
    await page.locator('.ask.live').waitFor();
    assert.equal(await page.locator('[data-do=answer-cancel]').count(), 0);
    await page.evaluate(() => demo.patch('s1', { prompt: { id: 'c', kind: 'choice', title: '用哪个？', cancellable: true, options: [{ id: '1', label: '甲' }, { id: '2', label: '乙' }] } }));
    await page.click('[data-do=answer-cancel]');
    await page.waitForFunction(() => !document.querySelector('.ask.live'));
    assert.deepEqual(await answers(page), [[[], '', 'cancel']]);
  });

  test('确认 7：正文没显示全时不能允许，数字键也不行；拒绝照常', async ({ page, shot }) => {
    await page.evaluate(() => { const { prompt } = demo.records.get('s1'); demo.patch('s1', { prompt: { ...prompt, id: 'cut', body: { ...prompt.body, truncated: true } } }); });
    await page.getByText('内容没有显示全，不能在这里允许').waitFor();
    assert.deepEqual(await page.locator('.ask .do button').evaluateAll((l) => l.map((b) => b.disabled)), [true, true, false]);
    await shot('K2 正文不全');
    await page.focus('[data-key=ask-2]');
    await page.keyboard.press('1'); await page.keyboard.press('2');
    await page.evaluate(() => { for (const i of [0, 1]) { const b = document.querySelector(`[data-key=ask-${i}]`); b.disabled = false; b.click(); } }); // 就算按钮被放开也发不出去
    await page.waitForTimeout(400);
    assert.equal((await answers(page)).length, 0);
    assert.equal(await page.locator('#ask').count(), 0);
    await page.keyboard.press('3');
    await page.waitForFunction(() => !document.querySelector('.ask.live'));
    assert.deepEqual(await answers(page), [[['n'], '']]);
  });

  test('确认 8：计划按 Markdown 显示，里面的代码不会执行', async ({ page, shot }) => {
    await page.evaluate(() => demo.ask('plan'));
    await page.locator('.ask-body.md h2', { hasText: '改预约冲突' }).waitFor();
    await shot('K3 确认计划');
    assert.equal(await page.locator('.ask-body.fold').count(), 1);
    await page.click('[data-do=ask-more]');
    assert.equal(await page.locator('.ask-body.md li').count(), 3);
    assert.equal(await page.locator('.ask-body.md table').count(), 1);
    assert.equal(await page.locator('.ask-body.md [onerror]').count(), 0);
    assert.equal(await page.evaluate(() => window.hacked), undefined);
    assert.match(await page.innerText('.ask-fill'), /选“先不开始，继续改计划”时一起告诉它/);
  });

  test('确认：只能看的窗口说明在等什么，没有可点的选项', async ({ page, shot }) => {
    const only = async (name) => {
      await page.getByText('这里只能看，要选的话请到终端').waitFor();
      assert.deepEqual(await page.locator('#prompt button').allInnerTexts(), ['去终端看'], name);
      assert.equal(await page.locator('#prompt :is(textarea, [role=checkbox])').count(), 0, name);
      assert.match(await page.innerText('#prompt'), /python manage\.py migrate/, name);
      await page.focus('#prompt .ask'); await page.keyboard.press('1');
      assert.equal(await page.locator('#rows .ask').count(), 0, '同一件事只有一张卡片');
    };
    const can = (answer) => page.evaluate((v) => { const { controls } = demo.records.get('s1'); demo.patch('s1', { controls: { ...controls, can: { ...controls.can, answer: v } } }); }, answer);
    await can(false); await only('不能回答');
    await shot('K4 只能看');
    await can(true);
    await page.locator('.ask .do button', { hasText: '拒绝' }).waitFor();
    // 能回答，但这个窗口不能往里写。
    await page.evaluate(async () => { const { Transcript } = await import('app/js/chat/transcript.js'); const d = Transcript.of('s1'); d.canSubmit = false; d.live.changed(); });
    await only('窗口只读');
    assert.equal((await answers(page)).length, 0);
  });

  test('确认：不确定有没有按到就锁住，换了新的确认框才能再选', async ({ page }) => {
    for (const [i, flag] of ['uncertain', 'timeout'].entries()) {
      await page.evaluate((f) => { demo.flags.answer = null; demo.ask('edit'); demo.ask('run'); demo.flags.answer = f; }, flag);
      await page.locator('.ask .do button', { hasText: '拒绝' }).click();
      await page.getByText('这里先不能再选，免得重复').waitFor();
      assert.ok((await page.locator('.ask .do button').evaluateAll((l) => l.map((b) => b.disabled))).every(Boolean), flag);
      assert.equal((await answers(page)).length, i + 1);
    }
    await page.evaluate(() => demo.ask('edit'));
    await page.waitForFunction(() => document.querySelector('.ask-opt')?.disabled === false);
  });

  test('确认：选择题一题接一题，可多选，可自填', async ({ page, shot }) => {
    await page.click('[data-act=choice]');
    await page.getByText('第 1 题，共 2 题').waitFor();
    await shot('A3 选择题');
    await page.click('.ask-opt >> nth=1');
    await page.getByText('第 2 题，共 2 题').waitFor();
    assert.ok(await page.locator('#askSend').isDisabled());
    await page.click('.ask-opt >> nth=0'); await page.click('.ask-opt >> nth=2');
    assert.deepEqual(await page.locator('.ask-opt').evaluateAll((l) => l.map((n) => n.getAttribute('aria-checked'))), ['true', 'false', 'true']);
    await page.click('#askSend');
    await page.waitForFunction(() => !document.querySelector('.ask'));
    assert.deepEqual((await log(page, 'answer')).map((x) => x[2]), [['2'], ['1', '3']]);
    await page.click('[data-act=choice]');
    await page.getByText('第 1 题').waitFor();
    await page.fill('#askText', '先问站里的人');
    await page.press('#askText', 'Enter');
    await page.getByText('第 2 题').waitFor();
    assert.equal((await log(page, 'answer')).at(-1)[3], '先问站里的人');
  });

  test('运行中：排队、撤回、插话，⌘ 回车用另一种，停止', async ({ page, shot }) => {
    // 回复的快慢由用例定，不和机器抢时间。
    const pace = (ms) => page.evaluate((v) => { demo.flags.replyStep = v; }, ms);
    await pace(200);
    await run(page);
    assert.ok(await page.locator('#sendGroup').isHidden(), '没写内容时只有停止');
    await page.fill('#input', '第一条排队');
    assert.equal(await page.getAttribute('#send', 'aria-label'), '排队');
    await page.press('#input', 'Enter');
    await page.locator('.queue-row', { hasText: '第一条排队' }).getByText('排队中').waitFor();
    assert.equal(await page.locator('.msg.user', { hasText: '第一条排队' }).count(), 0, '还没进入对话');
    await page.fill('#input', '第二条排队');
    await page.press('#input', 'Enter');
    await page.locator('.queue-row [data-do=queue-undo] >> nth=1').waitFor();
    await shot('A4 排队');
    await page.fill('#input', '写了一半');
    await page.click('.queue-row >> nth=1 >> [data-do=queue-undo]');
    await page.waitForFunction(() => document.querySelectorAll('.queue-row').length === 1);
    assert.equal(await page.inputValue('#input'), '第二条排队\n写了一半');
    await page.evaluate(() => { demo.flags.steerLag = 2500; }); // 机器忙时也来得及看到“插话”这一行
    await page.fill('#input', '先别动北站');
    await page.press('#input', 'Meta+Enter');
    await page.locator('.queue-row', { hasText: '先别动北站' }).getByText('插话').waitFor();
    await page.locator('.msg.user', { hasText: '先别动北站' }).waitFor();
    await pace(10);
    await page.locator('.msg.user', { hasText: '第一条排队' }).waitFor({ timeout: 15000 });
    await pace(200);
    assert.equal(await page.locator('.queue-row').count(), 0);
    assert.equal(await page.locator('.msg.user', { hasText: '第一条排队' }).count(), 1);
    await page.click('#stop');
    await page.getByText('已停止').waitFor();
    assert.ok(await page.locator('#send').isVisible());
  });

  test('停止：有结果之前不发送、字留着；离开又回来也一样；没开始回答就停的说明文字退回了终端', async ({ page, shot }) => {
    await run(page);
    await page.evaluate(() => { demo.flags.stopLag = 5000; demo.flags.stopReason = 'text_returned'; });
    const before = (await log(page, 'written')).length;
    await page.click('#stop');
    await page.waitForFunction(() => demo.records.get('t1').session.state === 'idle');
    await page.locator('#stop[aria-label=正在停止]:disabled').waitFor();
    assert.equal(await page.getAttribute('#input', 'placeholder'), '正在停止，停下后再发');
    await page.fill('#input', '停下后再说');
    await page.press('#input', 'Enter');
    await shot('停止中');
    await go(page, 's4', '导出');
    assert.equal(await page.getAttribute('#input', 'placeholder'), '继续对话', '别的会话不受影响');
    await tide(page);
    await page.locator('#stop[aria-label=正在停止]:disabled').waitFor();
    await page.press('#input', 'Enter');
    assert.equal(await page.inputValue('#input'), '停下后再说');
    await page.locator('#send:enabled').waitFor();
    assert.ok(await page.locator('#stop').isHidden());
    assert.equal((await log(page, 'written')).length, before, '停下前没有发');
    await page.evaluate(() => { demo.flags.stopLag = 0; });
    await page.press('#input', 'Enter');
    await page.locator('.msg.user', { hasText: '停下后再说' }).waitFor();
    await page.waitForFunction((n) => demo.log.filter(([k]) => k === 'written').length === n, before + 1);
    await page.locator('#stop:enabled').waitFor();
    await page.click('#stop');
    await page.locator('#dockNote', { hasText: '刚发的话退回了终端输入框' }).getByText('打开终端').waitFor();
    await shot('没开始回答就停');
  });

  test('以为还在运行而选了排队，后台直接写入：当成已发，不标排队', async ({ page }) => {
    await run(page);
    await page.evaluate(() => { demo.flags.delivery = 'written'; });
    await page.fill('#input', '其实已经空闲');
    assert.equal(await page.getAttribute('#send', 'aria-label'), '排队');
    await page.evaluate(() => { window.saw = []; new MutationObserver(() => { const t = document.querySelector('.queue-row')?.innerText; if (t) saw.push(t); }).observe(document.body, { childList: true, subtree: true, characterData: true }); });
    await page.press('#input', 'Enter');
    await page.locator('.msg.user', { hasText: '其实已经空闲' }).waitFor();
    assert.equal(await page.locator('.queue-row').count(), 0);
    assert.ok((await page.evaluate(() => saw)).every((t) => !t.includes('排队中')), '等结果时只写正在发送');
    await page.evaluate(() => { demo.flags.delivery = 'queued'; });
    await page.fill('#input', '这条真的排队');
    await page.press('#input', 'Enter');
    await page.locator('.queue-row', { hasText: '这条真的排队' }).getByText('排队中').waitFor();
  });

  test('ccN 只剩后台命令在跑：带图直接发，不排队不插话；真在回答就退回；前面有排队的或别的来源照旧拦下', async ({ page, shot }) => {
    await run(page);
    const as = (source, queue = []) => page.evaluate(async ([v, q]) => { const { store } = await import('app/js/store.js'); demo.records.get('t1').session.source = v; store.update({ id: 't1', source: v }); demo.patch('t1', { queue: q }); }, [source, queue]);
    const attach = (text) => page.evaluate(async (t) => { const { draftOf } = await import('app/js/chat/drafts.js'); draftOf('t1').files.push({ id: `f${Math.random()}`, name: '图.png', mime: 'image/png', size: 9 }); const box = document.querySelector('#input'); box.value = t; box.dispatchEvent(new InputEvent('input', { bubbles: true })); }, text);
    await as('cc60');
    await attach('看这张图');
    assert.equal(await page.getAttribute('#send', 'aria-label'), '发送');
    assert.ok(await page.locator('#sendHow').isHidden());
    // 真在回答：退回来，图和字都在，不给排队和插话。
    await page.press('#input', 'Enter');
    const note = page.locator('#dockNote', { hasText: '带附件的消息不能排队或插话，已退回输入框' });
    await note.waitFor();
    assert.equal(await note.locator('.do button').count(), 0);
    assert.equal(await page.inputValue('#input'), '看这张图');
    assert.equal(await page.locator('.thumb, .file').count() > 0, true);
    await shot('真在回答时发图');
    // 前面有排队的：不插队，不发出去。
    await as('cc60', [{ id: 'q1', text: '先来的', attachments: 0, delivery: 'queue', removable: true }]);
    const sends = () => page.evaluate(() => demo.log.filter(([n]) => n === 'send' || n === 'written').length);
    const had = await sends();
    await page.press('#input', 'Enter');
    await page.getByText('等它这一轮结束再发。内容留在输入框里').waitFor();
    // 别的来源照旧。
    for (const other of ['pi', 'codex']) {
      await as(other);
      assert.equal(await page.getAttribute('#send', 'aria-label'), '排队');
      await page.press('#input', 'Enter');
      await page.getByText('等它这一轮结束再发。内容留在输入框里').waitFor();
    }
    assert.equal(await sends(), had);
    // 其实空闲：直接写入。
    await as('cc60');
    await page.evaluate(() => { demo.flags.delivery = 'written'; });
    await page.press('#input', 'Enter');
    await page.locator('.msg.user', { hasText: '看这张图' }).waitFor();
    assert.equal(await page.inputValue('#input'), '');
    assert.equal(await page.locator('.queue-row').count(), 0);
  });

  test('运行中：发送方式可以换并记住；只支持一种时没有选择', async ({ page }) => {
    await run(page);
    await page.fill('#input', 'x');
    await page.click('#sendHow');
    await page.click('#pop [data-id=steer]');
    assert.equal(await page.getAttribute('#send', 'aria-label'), '立即插话');
    assert.equal(await page.inputValue('#input'), 'x');
    await page.evaluate(() => { const r = demo.records.get('t1'); demo.patch('t1', { controls: { ...r.controls, can: { ...r.controls.can, steer: false } } }); });
    assert.equal(await page.getAttribute('#send', 'aria-label'), '排队');
    assert.ok(await page.locator('#sendHow').isHidden());
    await page.evaluate(() => { const r = demo.records.get('t1'); demo.patch('t1', { controls: { ...r.controls, can: { stop: true } } }); });
    assert.ok(await page.locator('#sendGroup').isHidden());
    assert.ok(await page.locator('#stop').isVisible());
  });

  test('新会话一直没对上记录：到点说明原因，重试只重新核对，对上了自动恢复', async ({ page, shot }) => {
    await page.evaluate(async () => { demo.flags.unproven = true; (await import('app/js/chat/transcript.js')).WAIT.prove = 700; });
    await page.click('#newBtn');
    await page.locator('.start #input:enabled').waitFor();
    await page.fill('#input', 'hi');
    await page.press('#input', 'Enter');
    await page.locator('#now', { hasText: '正在启动' }).waitFor();
    const said = page.locator('#now', { hasText: '无法核实这个会话的记录' });
    await said.waitFor();
    assert.equal(await page.locator('#now svg, #now .spin').count(), 0, '不再转圈');
    assert.equal(await page.locator('.msg.user', { hasText: 'hi' }).count(), 1, '首句还在');
    assert.ok(await page.locator('#input').isDisabled());
    assert.equal(await page.innerText('#dockNote'), '');
    await shot('U1 新会话对不上记录');
    // 重试：重新等，不重发。
    await page.click('#now [data-do=retry]');
    await page.locator('#now', { hasText: '正在启动' }).waitFor();
    assert.equal((await log(page, 'prove')).length, 1);
    assert.equal((await log(page, 'create')).length, 1);
    await said.waitFor();
    // 在终端等确认的时间不算。
    const id = await page.evaluate(() => [...demo.records.values()].find((r) => r.session.provisional).session.id);
    const state = (s) => page.evaluate(([i, v]) => { demo.records.get(i).session.state = v; demo.patch(i, { state: v }); }, [id, s]);
    await state('waiting');
    await said.waitFor({ state: 'detached' });
    await page.waitForTimeout(900);
    assert.equal(await said.count(), 0);
    await state('running');
    await page.locator('#now', { hasText: '正在启动' }).waitFor();
    await said.waitFor();
    // 切走再回来，结论还在；从左栏打开终端也行。
    await tide(page);
    await page.click(`.agent[data-id=${id}]`);
    await said.waitFor();
    // 后台对上以后不用点任何东西。
    await page.evaluate((i) => demo.prove(i), id);
    await page.locator('#input:enabled').waitFor();
    assert.equal(await said.count(), 0);
    assert.equal((await log(page, 'written')).length, 0, '从头到尾没有再发');
  });

  test('左栏的临时会话：先核对，到点说明原因，给重试和打开终端', async ({ page, shot }) => {
    await page.evaluate(async () => {
      (await import('app/js/chat/transcript.js')).WAIT.prove = 700;
      demo.flags.unproven = true;
      const from = demo.records.get('t1');
      demo.records.set('tmp-x', { ...from, session: { ...from.session, id: 'tmp-x', title: '刚打开的', provisional: true, state: 'done' }, messages: from.messages.slice(-2) });
      demo.patch('t1', { state: 'done' });
    });
    await page.click('.agent[data-id=tmp-x]');
    await page.getByText('正在核对这个会话的记录').waitFor();
    assert.ok(await page.locator('.load [data-id=term]').isVisible(), '等的时候也能去终端');
    await page.getByText('无法核实这个会话的记录').waitFor();
    assert.equal(await page.locator('#rows .msg').count(), 0, '不借别的记录');
    await shot('U2 左栏临时会话对不上');
    assert.deepEqual(await page.locator('.err .do button').allInnerTexts(), ['重试', '打开终端']);
    await page.click('.err [data-do=retry]');
    await page.getByText('正在核对这个会话的记录').waitFor();
    await page.evaluate(() => demo.prove('tmp-x'));
    await page.locator('#input:enabled').waitFor();
    assert.ok(await page.locator('#rows .msg').count() > 0);
  });

  test('按了发送却发不出去时说一声，原因过去自动收起，不补发', async ({ page }) => {
    await tide(page);
    const note = page.locator('#dockNote');
    // 会话正在重读。
    await page.evaluate(() => { demo.flags.openLag = 700; demo.emit('session.reset', { sessionId: 't1' }); });
    await page.fill('#input', '第一句');
    await page.press('#input', 'Enter');
    await note.getByText('正在核对会话，好了再发').waitFor();
    await page.waitForFunction(() => !document.querySelector('#dockNote').textContent);
    assert.equal(await page.inputValue('#input'), '第一句');
    assert.equal((await log(page, 'written')).length, 0);
    // 上一条还没有结果。
    await page.evaluate(() => { demo.flags.refuse = { code: 'busy', lag: 700 }; });
    await page.press('#input', 'Enter');
    await page.fill('#input', '第二句');
    await page.press('#input', 'Enter');
    await note.getByText('上一条还在发送').waitFor();
    await note.getByText('现在还不能发送').waitFor();
    assert.equal((await log(page, 'refused')).length, 1);
    assert.match(await page.inputValue('#input'), /第二句/);
    // 正在运行，又不支持排队和插话。
    await page.evaluate(() => { const r = demo.records.get('t1'); demo.patch('t1', { state: 'running', controls: { ...r.controls, can: { stop: true } } }); });
    await page.press('#input', 'Enter');
    await note.getByText('等它做完再发').waitFor();
    await page.evaluate(() => demo.patch('t1', { state: 'idle' }));
    await page.waitForFunction(() => !document.querySelector('#dockNote').textContent);
    assert.equal((await log(page, 'written')).length, 0);
  });

  test('中断和回退：中断是一行小字，被退掉的内容整段消失', async ({ page, shot }) => {
    await tide(page);
    const ask = async (text) => { await page.fill('#input', text); await page.press('#input', 'Enter'); await page.locator('.msg.user', { hasText: text }).waitFor(); await page.locator('#stop').waitFor(); await page.evaluate(() => demo.interrupt('t1')); await page.locator('#stop').waitFor({ state: 'hidden' }); };
    const before = await page.evaluate(() => demo.records.get('t1').messages.map((m) => m.id));
    await ask('先查甲站');
    await ask('再查乙站');
    const marks = page.locator('#rows .note-line', { hasText: '已中断' });
    assert.equal(await marks.count(), 2);
    assert.equal(await page.locator('.msg.user', { hasText: '已中断' }).count(), 0, '不是用户气泡');
    assert.equal(await page.locator('.msg.user', { hasText: 'interrupted' }).count(), 0);
    assert.ok(await page.locator('#now .now').count() === 0, '不再显示正在处理');
    await shot('U3 已中断');
    await page.fill('#input', '还没发的草稿');
    const at = await page.evaluate(() => demo.records.get('t1').messages.find((m) => m.blocks.some((b) => b.text === '先查甲站')).id);
    await page.evaluate((i) => demo.rewind('t1', i), at);
    await page.locator('.msg.user', { hasText: '先查甲站' }).waitFor({ state: 'detached' });
    assert.equal(await page.locator('.msg.user', { hasText: '再查乙站' }).count(), 0);
    assert.equal(await marks.count(), 0);
    assert.deepEqual(await page.evaluate(async () => (await import('app/js/chat/transcript.js')).Transcript.of('t1').messages.map((m) => m.id)), before);
    assert.equal(await page.inputValue('#input'), '还没发的草稿', '草稿不动');
    // 回退后重发一样的话，只有新的这一条。
    await ask('先查甲站');
    assert.equal(await page.locator('.msg.user', { hasText: '先查甲站' }).count(), 1);
    // 没在看的时候回退，回来也不留旧内容。
    await go(page, 's4', '导出');
    await page.evaluate(() => { const m = demo.records.get('t1').messages; demo.rewind('t1', m.find((x) => x.blocks.some((b) => b.text === '先查甲站')).id); });
    await tide(page);
    assert.equal(await page.locator('.msg.user', { hasText: '先查甲站' }).count(), 0);
    await ask('先查甲站');
    // 发出后宿主才发现前面回退过，整份重读：本地那条还没换成正式的，正式记录也不带点击编号，要认出是同一句，只显示一条。
    await page.evaluate(() => { demo.flags.delivery = 'written'; });
    for (const whole of [false, true]) {
      const text = whole ? '从头重来' : '换个问法';
      await page.fill('#input', text); await page.press('#input', 'Enter');
      const mine = page.locator('.msg.user', { hasText: text });
      await mine.waitFor();
      await page.waitForFunction(async () => !(await import('app/js/chat/transcript.js')).Transcript.of('t1').sending);
      await page.evaluate(([all, t]) => {
        const list = demo.records.get('t1').messages;
        const cut = all ? 0 : list.findIndex((m) => m.blocks.some((b) => b.text === '先查甲站'));
        list.splice(cut, list.length, { id: `formal-${all}`, role: 'user', state: 'done', ts: Date.now(), blocks: [{ id: 'p', type: 'plain', text: t }] }, { id: `gone-${all}`, role: 'assistant', state: 'done', blocks: [] });
        demo.rewind('t1', `gone-${all}`);
      }, [whole, text]);
      await page.locator(`.msg.user[data-id=formal-${whole}]`).waitFor();
      await page.waitForTimeout(200);
      assert.equal(await mine.count(), 1, whole ? '前面全退掉了' : '退掉了一段');
      assert.equal(await page.locator('.msg.user', { hasText: '先查甲站' }).count(), 0);
    }
  });

  test('发不出去：每种原因都说清楚并给下一步', async ({ page, shot }) => {
    await tide(page);
    const refuse = async (code) => { await page.evaluate((c) => { demo.flags.refuse = { code: c, clearable: true, keep: c === 'agent_working' }; }, code); await page.fill('#input', '继续'); await page.press('#input', 'Enter'); await page.locator('.dock-note .say').waitFor(); };
    for (const [code, title, buttons] of [
      ['agent_working', '正在处理上一件事', ['排队发送', '立即插话']], ['terminal_draft', '终端里还有一段没发的内容', ['去终端看', '清空并发送']],
      ['composer_unrecognized', '没找到终端里的输入框', ['去终端看', '重试']], ['screen_changing', '画面一直在变', ['重试', '去终端看']],
      ['status_unknown', '看不出它现在是空闲还是在运行', ['重试', '去终端看']], ['busy', '现在还不能发送', ['去终端看', '重试']],
      ['blocked', '它在等你确认', ['打开终端']], ['binding_stale', '会话记录刚刚变过', ['重新读取', '去终端看']],
      ['unsupported_type', '收不了这种附件', []], ['unsupported', '不能在这里发', ['去终端看']],
    ]) {
      await refuse(code);
      const text = await page.innerText('#dockNote');
      assert.ok(text.includes(title), text);
      assert.doesNotMatch(text, /正在忙/);
      assert.match(text, /没有发出/, code);
      assert.deepEqual(await page.locator('#dockNote .do button').allInnerTexts(), buttons);
      assert.equal(await page.inputValue('#input'), '继续', '文字还在');
      await page.click('[data-do=note-close]');
    }
    // 重新读取只核对记录，不替用户再发。
    const sends = (await log(page, 'refused')).length;
    await refuse('binding_stale');
    await page.click('#dockNote [data-do=retry]');
    await page.locator('#dockNote .say').waitFor({ state: 'detached' });
    assert.equal(await page.inputValue('#input'), '继续');
    assert.equal((await log(page, 'refused')).length, sends + 1);
    assert.equal((await log(page, 'written')).length, 0);
    // 不能清的草稿只给去终端。
    await page.locator('#send:enabled').waitFor();
    await page.evaluate(() => { demo.flags.refuse = { code: 'terminal_draft' }; });
    await page.press('#input', 'Enter');
    await page.getByText('到终端发掉或删掉它').waitFor();
    assert.deepEqual(await page.locator('#dockNote .do button').allInnerTexts(), ['去终端看']);
    await page.click('[data-do=note-close]');
    await refuse('terminal_draft');
    await shot('A5 终端里有草稿');
    await page.click('[data-do=clear-send]');
    assert.equal(await page.evaluate(() => document.activeElement.textContent), '取消', '默认停在取消');
    await shot('A6 清空前确认');
    await page.keyboard.press('Escape');
    assert.equal((await log(page, 'how')).length, 0);
    assert.equal(await page.inputValue('#input'), '继续');
    await page.click('[data-do=clear-send]');
    await page.click('#ask [value=yes]');
    await page.locator('.msg.user', { hasText: '继续' }).waitFor();
    assert.equal((await log(page, 'how'))[0][1].clearDraft, true);
    assert.equal(await page.innerText('#dockNote'), '');
  });

  test('模型、强度、模式：键盘可用，能搜索，危险模式要确认', async ({ page, shot }) => {
    await go(page, 'r1', '冰箱');
    await page.focus('[data-key=ctl-model]');
    await page.keyboard.press('Enter');
    await page.locator('#pop .find input').waitFor();
    await page.keyboard.type('代码');
    assert.deepEqual(await page.locator('#pop .row:visible .lbl').allInnerTexts(), ['代码专用']);
    const gap = await page.evaluate(() => document.querySelector('[data-key=ctl-model]').getBoundingClientRect().top - document.querySelector('#pop').getBoundingClientRect().bottom);
    assert.ok(gap >= 0 && gap <= 8, `列表变短后弹层离按钮 ${gap}`);
    await shot('A7 搜索模型');
    await page.keyboard.press('Enter');
    await page.locator('[data-key=ctl-model]', { hasText: '代码专用' }).waitFor();
    assert.equal(await page.evaluate(() => document.activeElement.dataset.key), 'ctl-model');
    assert.match(await page.textContent('#dockSay'), /模型已换成 代码专用/);
    await go(page, 's4', '导出');
    await page.click('[data-key=ctl-effort]');
    assert.equal(await page.locator('#pop [aria-checked=true]').innerText(), '高');
    assert.equal((await page.innerText('[data-key=ctl-effort]')).trim(), '推理 高');
    assert.equal(await page.getAttribute('[data-key=ctl-effort]', 'title'), '推理强度：高');
    await page.keyboard.press('ArrowDown'); await page.keyboard.press('Enter');
    await page.locator('[data-key=ctl-effort]', { hasText: '最高' }).waitFor();
    await page.click('[data-key=ctl-mode]');
    await shot('A8 选择模式');
    await page.click('#pop [data-id=all]');
    await page.getByText('切到“跳过所有确认”？').waitFor();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => !document.querySelector('#ask'));
    assert.ok(!(await log(page, 'set')).some((x) => x[2] === 'all'), '默认按钮是取消');
    await page.click('[data-key=ctl-mode]'); await page.click('#pop [data-id=all]'); await page.click('#ask [value=yes]');
    await page.locator('.ctl.risky', { hasText: '跳过所有确认' }).waitFor();
    assert.deepEqual((await log(page, 'set')).at(-1), ['set', 'mode', 'all', true]);
    await page.click('[data-key=ctl-model]'); await page.click('#pop [data-id=haiku]');
    await page.locator('[data-key=ctl-model]', { hasText: 'Haiku' }).waitFor();
    await page.evaluate(() => { demo.flags.unsure = true; });
    await page.click('[data-key=ctl-mode]'); await page.click('#pop [data-id=plan]');
    await page.getByText('不确定模式有没有换成').waitFor();
    assert.match(await page.innerText('[data-key=ctl-mode]'), /跳过所有确认/, '没核实就不改显示');
  });

  test('换模型 2：弹出别的确认框时说清没有切换，控件不消失', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    const model = page.locator('[data-key=ctl-model]');
    await model.waitFor();
    const before = await model.innerText();
    const mode = await page.innerText('[data-kind=mode]');
    const pick = async (id) => { await model.click(); await page.click(`#pop [data-id=${id}]`); };
    for (const [reason, text] of [['needs_credits', '这个模型要另外购买额度，没有切换。'], ['unexpected_dialog', '终端里弹出了一个没见过的确认框，已经退回，没有切换。']]) {
      await page.evaluate((r) => { demo.flags.dialog = { reason: r, hold: true }; }, reason);
      await pick('haiku');
      // 框开着的那一会儿模式读不到，位置还在，也不显示旧值。
      await page.locator('.ctl.fixed[data-kind=mode][title^="模式：现在读不到"]').waitFor();
      await page.evaluate(() => { demo.flags.dialog.hold = false; });
      await page.locator('#dockNote', { hasText: text }).waitFor();
      await page.waitForFunction((m) => document.querySelector('[data-kind=mode]').innerText === m, mode);
      await page.waitForTimeout(100);
      assert.ok((await page.innerText('#dockNote')).includes(text), '框关掉以后说明还在');
      assert.equal(await page.locator('#dockNote').getByText('打开终端').count(), 0, '已经退回，不用去终端');
      assert.equal(await model.innerText(), before);
      assert.equal(await page.locator('#ask').count(), 0, '不问要不要购买');
      if (reason === 'needs_credits') await shot('F1 要另外购买额度');
    }
    // 退回以后照常能发，说明随之收起。
    await page.fill('#input', '接着说');
    await page.press('#input', 'Enter');
    await page.locator('.msg.user', { hasText: '接着说' }).waitFor();
    assert.equal(await page.locator('#dockNote [role=alert]').count(), 0);
    await page.click('#stop'); await page.locator('#send').waitFor();
    // 退不回去：让用户去终端。
    await page.evaluate(() => { demo.flags.dialog = { reason: 'unexpected_dialog', stuck: true }; });
    await pick('haiku');
    await page.locator('#dockNote', { hasText: '终端里还开着一个确认框，没能退回' }).getByText('打开终端').waitFor();
    assert.equal(await page.locator('[data-kind=mode]').count(), 1);
    await shot('F2 退不回去');
  });

  test('发送 3：一直没进入对话、宿主不回话，都不会停在“正在发送”', async ({ page, shot }) => {
    await page.click('[data-id=t1].agent');
    await page.locator('#input:enabled').waitFor();
    await page.evaluate(async () => { Object.assign((await import('app/js/chat/transcript.js')).WAIT, { seen: 900, reply: 2500 }); demo.flags.delivery = 'queued'; });
    await page.fill('#input', '没有进去的话');
    await page.press('#input', 'Enter');
    const row = page.locator('.msg.user', { hasText: '没有进去的话' });
    await row.getByText('正在发送').waitFor();
    await row.getByText('还没看到它进入对话').waitFor();
    await row.getByText('打开终端').waitFor();
    assert.equal(await row.getByText('正在发送').count(), 0);
    await shot('F3 没有进入对话');
    // 晚到的正式记录照常合成一条，提醒跟着消失。
    await page.evaluate(() => demo.patch('t1', { ops: [{ op: 'upsert', message: { id: 'late', role: 'user', state: 'done', blocks: [{ id: 'p', type: 'plain', text: '没有进去的话' }] } }] }));
    await page.locator('.msg.user[data-id=late]').waitFor();
    assert.equal(await row.count(), 1);
    assert.equal(await row.locator('.sent-err').count(), 0);
    // 宿主一直不回话：到点放开输入框，不自动重发。
    await page.evaluate(() => { demo.flags.delivery = null; demo.flags.mute = true; });
    await page.fill('#input', '没有回音');
    await page.press('#input', 'Enter');
    const mute = page.locator('.msg.user', { hasText: '没有回音' });
    await mute.getByText('未确认是否发出').waitFor();
    await page.fill('#input', '下一句');
    await page.locator('#send:enabled').waitFor();
    assert.equal(await page.evaluate(() => demo.log.filter(([k]) => k === 'mute').length), 1);
  });

  const idle = (page, id) => page.evaluate((i) => demo.patch(i, { state: 'idle' }), id);
  const real = (page, id, text, role = 'user', images = 0) => page.evaluate(([i, t, r, n]) => demo.patch('t1', { ops: [{ op: 'upsert', message: { id: i, role: r, state: 'done', blocks: [...Array.from({ length: n }, (_, k) => ({ id: `g${k}`, type: 'image', name: '图' })), r === 'user' ? { id: 'p', type: 'plain', text: t } : { id: 'x', type: 'text', md: t }] } }] }), [id, text, role, images]);
  const order = (page) => page.evaluate(async () => (await import('app/js/chat/transcript.js')).Transcript.of('t1').messages.map((m) => m.blocks.map((b) => b.text || b.md || '').join('')).slice(-4));
  const away = async (page) => { await page.click('#bar [data-id=term]'); await page.locator('#term').waitFor(); await page.click('#bar [data-id=chat]'); await page.locator('#input:enabled').waitFor(); };
  const unsureOne = async (page, text) => { await page.evaluate(() => { demo.flags.delivery = 'uncertain'; }); await page.fill('#input', text); await page.press('#input', 'Enter'); await page.locator('.msg.user', { hasText: text }).getByText('未确认是否发出').waitFor(); };

  test('不确定的消息 1：留在发送时的位置，后来的排在下面；有了新消息就变灰', async ({ page, shot }) => {
    await go(page, 't1', '缺测'); await idle(page, 't1');
    await unsureOne(page, '你看看这个');
    const row = page.locator('.msg.user', { hasText: '你看看这个' });
    assert.deepEqual(await row.locator('.sent-err button').allInnerTexts(), ['打开终端', '放回输入框', '不用了，移除']);
    await shot('T1 不确定');
    // 用户在终端里发了另一句，它答了；切到终端再回来、切会话再回来，顺序都不变。
    await page.click('#bar [data-id=term]'); await page.locator('#term').waitFor();
    await real(page, 'n1', '这个做了吗'); await real(page, 'n2', '我先核对提交记录。', 'assistant');
    await page.click('#bar [data-id=chat]'); await page.locator('.msg[data-id=n2]').waitFor();
    const want = ['你看看这个', '这个做了吗', '我先核对提交记录。'];
    assert.deepEqual((await order(page)).slice(-3), want);
    await row.locator('.sent-err.past', { hasText: '当时没能确认有没有发出' }).waitFor();
    await shot('T2 后来又有消息');
    await go(page, 's4', '导出'); await page.evaluate(() => demo.emit('session.reset', { sessionId: 't1' })); await go(page, 't1', '缺测');
    await page.locator('#input:enabled').waitFor();
    assert.deepEqual((await order(page)).slice(-3), want);
    await real(page, 'n3', '核对完了。', 'assistant');
    await away(page);
    assert.deepEqual(await order(page), [...want, '核对完了。']);
    // 不同文、图片数不同的不合并；同文的合并，红字和存着的草稿一起去掉。
    await real(page, 'n4', '你看看这个', 'user', 1); await page.locator('.msg[data-id=n4]').waitFor();
    assert.equal(await page.locator('.sent-err').count(), 1);
    await real(page, 'n5', '你看看这个'); await page.waitForFunction(() => !document.querySelector('.sent-err'));
    assert.equal(await page.evaluate(async () => (await import('app/js/chat/transcript.js')).Transcript.of('t1').messages.filter((m) => m.local).length), 0);
    assert.equal(await page.locator('.msg.user', { hasText: '你看看这个' }).count(), 2);
  });

  test('不确定的消息 2：后一条先认出来，前一条晚到也能合并；在终端时到的，回来就合并', async ({ page }) => {
    await go(page, 't1', '缺测'); await idle(page, 't1');
    await unsureOne(page, '第一句');
    await unsureOne(page, '第二句');
    await real(page, 'm2', '第二句'); await page.locator('.msg[data-id=m2]').waitFor();
    assert.equal(await page.locator('.msg.user', { hasText: '第二句' }).count(), 1);
    assert.equal(await page.locator('.sent-err').count(), 1);
    await page.click('#bar [data-id=term]'); await page.locator('#term').waitFor();
    await real(page, 'm1', '第一句');
    await page.click('#bar [data-id=chat]'); await page.locator('.msg[data-id=m1]').waitFor();
    assert.equal(await page.locator('.sent-err').count(), 0);
    assert.equal(await page.locator('.msg.user', { hasText: '第一句' }).count(), 1);
  });

  test('不确定的消息 3：放回输入框接在原有内容后面；移除要干净；迟到的失败不再放一次', async ({ page }) => {
    await go(page, 't1', '缺测'); await idle(page, 't1');
    await unsureOne(page, '甲');
    await page.fill('#input', '正在写');
    await page.click('.msg.user [data-do=restore]');
    assert.equal(await page.inputValue('#input'), '正在写\n甲');
    assert.equal(await page.locator('.sent-err').count(), 0);
    await page.getByText('终端里要是已经有这条，就不用再发了').waitFor();
    await page.fill('#input', '');
    await unsureOne(page, '乙');
    await page.click('.msg.user [data-do=forget]');
    await page.waitForFunction(() => !document.querySelector('.sent-err'));
    assert.equal(await page.inputValue('#input'), '');
    await page.waitForFunction(() => !demo.drafts.get('t1')?.text);
    // 超时说不准，不能当成没发出。
    await page.evaluate(() => { demo.flags.delivery = null; demo.flags.refuse = { code: 'timeout' }; });
    await page.fill('#input', '丙'); await page.press('#input', 'Enter');
    await page.locator('.msg.user', { hasText: '丙' }).getByText('未确认是否发出').waitFor();
    assert.equal(await page.inputValue('#input'), '');
  });

  test('明确没发出：从对话里移走，文字和图片退回输入框，不盖住正在写的，光标不动', async ({ page, shot }) => {
    await go(page, 't1', '缺测'); await idle(page, 't1');
    const slow = (extra) => page.evaluate((x) => { demo.flags.refuse = x; }, extra);
    const count = () => page.locator('.msg.user').count();
    const had = await count();
    await page.evaluate(async () => { const { draftOf } = await import('app/js/chat/drafts.js'); draftOf('t1').files.push({ id: 'f1', name: '图.png', mime: 'image/png', size: 9 }); });
    await slow({ code: 'attachment_failed', residue: true });
    await page.fill('#input', '看这张图'); await page.press('#input', 'Enter');
    await page.getByText('终端输入框里还留着这张图，删掉后再发').waitFor();
    await page.locator('#dockNote').getByText('打开终端').waitFor();
    assert.equal(await page.inputValue('#input'), '看这张图'); assert.equal(await count(), had);
    assert.equal(await page.evaluate(async () => (await import('app/js/chat/drafts.js')).draftOf('t1').files.length), 1);
    await shot('T3 图片没放进去');
    await page.evaluate(async () => { (await import('app/js/chat/drafts.js')).draftOf('t1').files.length = 0; });
    // 等结果时又写了新的，光标在中间。
    await slow({ code: 'status_unknown', lag: 900 });
    await page.fill('#input', '旧的'); await page.press('#input', 'Enter');
    await page.fill('#input', '新写的'); await page.evaluate(() => document.querySelector('#input').setSelectionRange(1, 1));
    await page.getByText('已经接在输入框原有内容的后面').waitFor();
    assert.deepEqual(await page.evaluate(() => { const i = document.querySelector('#input'); return [i.value, i.selectionStart]; }), ['新写的\n旧的', 1]);
    assert.equal(await count(), had);
    assert.equal(await page.locator('#dockNote [data-do=deliver]').count(), 0, '混了别的内容，不给直接重发');
    // 正在组字：等上屏再接。
    await slow({ code: 'status_unknown', lag: 300 });
    await page.fill('#input', '丁'); await page.press('#input', 'Enter');
    await page.evaluate(() => { const i = document.querySelector('#input'); i.dispatchEvent(new CompositionEvent('compositionstart')); i.value = 'ni'; i.dispatchEvent(new InputEvent('input', { bubbles: true })); });
    await page.waitForTimeout(700);
    assert.equal(await page.inputValue('#input'), 'ni');
    await page.evaluate(() => { const i = document.querySelector('#input'); i.value = '你'; i.dispatchEvent(new InputEvent('input', { bubbles: true })); i.dispatchEvent(new CompositionEvent('compositionend')); });
    await page.waitForFunction(() => document.querySelector('#input').value === '你\n丁');
  });

  test('来源报错 1：中文说明、可展开原文，不露编号、密钥和地址', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    const raw = '402 {"error":{"message":"Insufficient Balance","type":"billing"},"request_id":"req_011CaBcDeFgHiJk"}\nPOST https://api.example.com/v1/chat?key=abc 10.2.3.4:8080\nAuthorization: Bearer abcdef123456\nkey sk-live-abcdefghijk 见 /Users/someone/.config\n<img src=x onerror=alert(1)>';
    const put = (block) => page.evaluate((b) => demo.patch('s4', { ops: [{ op: 'upsert', message: { id: 'bad', role: 'assistant', state: 'done', blocks: [{ id: 'e', type: 'error', ...b }] } }], state: 'idle' }), block);
    await put({ kind: 'credits', detail: raw });
    const box = page.locator('.turn-err');
    await box.getByText('余额不足', { exact: true }).waitFor();
    assert.equal(await box.locator('pre').isVisible(), false, '原文默认收起');
    await box.locator('summary').click();
    const shown = await box.locator('pre').innerText();
    assert.match(shown, /402 .*Insufficient Balance/);
    for (const secret of ['req_011', 'example.com', '10.2.3.4', 'abcdef123456', 'sk-live', 'someone', 'key=abc']) assert.ok(!(await box.innerHTML()).includes(secret), secret);
    assert.match(shown, /<img src=x/);
    assert.equal(await box.locator('img').count(), 0);
    await shot('G1 余额不足');
    for (const [kind, title] of [['auth', '登录失效了'], ['rate_limit', '请求太频繁，被限流了'], ['timeout', '连接超时'], ['network', '连不上服务'], ['没见过的', '这一轮出错了'], [undefined, '这一轮出错了'], ['constructor', '这一轮出错了']]) {
      await put({ ...(kind ? { kind } : {}), ...(kind === 'rate_limit' ? { resetsAt: Date.now() + 3600e3 } : {}) });
      await box.getByText(title, { exact: true }).waitFor();
      assert.equal(await box.locator('details').count(), 0, '没有原文就不给展开');
      assert.equal(await box.getByText('去终端看').count(), kind === 'auth' ? 1 : 0);
      if (kind === 'rate_limit') assert.match(await box.innerText(), /大约.+恢复。/);
    }
  });

  test('来源报错 2：最后一轮能重发，不动草稿；带图的放回输入框', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    const fail = (id, blocks) => page.evaluate(([k, b]) => demo.patch('s4', { state: 'idle', ops: [{ op: 'upsert', message: { id: `u${k}`, role: 'user', state: 'done', blocks: b } }, { op: 'upsert', message: { id: `e${k}`, role: 'assistant', state: 'done', blocks: [{ id: 'e', type: 'error', kind: 'timeout', detail: 'timed out' }] } }] }), [id, blocks]);
    await fail(1, [{ id: 'p', type: 'plain', text: '按周导出' }]);
    const again = (id) => page.locator(`.msg[data-id=e${id}] [data-do=resend]`);
    await again(1).waitFor();
    assert.equal(await again(1).innerText(), '重发');
    await page.fill('#input', '写了一半的草稿');
    // 正在运行时不给重发。
    await page.evaluate(() => demo.patch('s4', { state: 'running' }));
    await again(1).waitFor({ state: 'hidden' });
    await page.evaluate(() => demo.patch('s4', { state: 'idle' }));
    await shot('G2 能重发');
    await again(1).evaluate((b) => { b.click(); b.click(); });
    await page.waitForFunction(() => [...document.querySelectorAll('.msg.user')].filter((m) => m.innerText.includes('按周导出')).length === 2);
    assert.equal(await page.inputValue('#input'), '写了一半的草稿');
    await page.locator('#stop').waitFor(); await page.click('#stop'); await page.locator('#send').waitFor();
    assert.equal(await again(1).isVisible(), false, '后面已经有新的一轮');
    await fail(2, [{ id: 'i', type: 'image' }, { id: 'p', type: 'plain', text: '看这张图' }]);
    await again(2).waitFor();
    assert.equal(await again(2).innerText(), '放回输入框');
    await again(2).click();
    await page.getByText('输入框里已有草稿').waitFor();
    assert.equal(await page.inputValue('#input'), '写了一半的草稿');
    await page.fill('#input', '');
    await again(2).click();
    await page.getByText('原来的 1 张图片要重新添加').waitFor();
    assert.equal(await page.inputValue('#input'), '看这张图');
  });

  test('强度用中文：低、中、高、很高、最高，认不出的照原样，读不到不写值', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    const effort = page.locator('[data-key=ctl-effort]');
    await effort.waitFor();
    const give = (current) => page.evaluate((c) => { const { controls } = demo.records.get('s4'); demo.patch('s4', { controls: { ...controls, effort: { ...(c ? { current: c } : {}), settable: true, options: ['low', 'medium', 'high', 'xhigh', 'max', 'persistent'].map((id) => ({ id, label: id })) } } }); }, current);
    await give();
    await page.waitForFunction(() => document.querySelector('[data-key=ctl-effort]').innerText.replace(/\s+/g, ' ').trim() === '推理 未知');
    assert.equal(await effort.getAttribute('aria-label'), '推理强度：还没读到现在用的');
    await effort.click(); await page.locator('#pop .why', { hasText: '还没读到这个会话现在用的推理强度' }).waitFor();
    assert.equal(await page.locator('#pop [aria-checked=true]').count(), 0); await shot('F6 强度未知'); await page.keyboard.press('Escape');
    await give('xhigh');
    await page.waitForFunction(() => document.querySelector('[data-key=ctl-effort]').innerText.trim() === '推理 很高');
    assert.equal(await effort.getAttribute('title'), '推理强度：很高');
    await effort.click();
    assert.deepEqual((await page.locator('#pop [data-do=ctl-set]').allInnerTexts()).map((t) => t.trim()), ['低', '中', '高', '很高', '最高', 'persistent']);
    await shot('F4 强度中文');
    await page.click('#pop [data-id=max]');
    await page.waitForFunction(() => document.querySelector('#dockSay').textContent === '推理强度已换成 最高');
    await give('persistent');
    await page.waitForFunction(() => document.querySelector('[data-key=ctl-effort]').innerText.trim() === '推理 persistent');
  });

  test('换模型 4：要重读对话的直接换好再说一声；要用户自己选的带去终端', async ({ page, shot }) => {
    const chip = page.locator('[data-key=ctl-model]');
    const note = page.locator('#dockNote');
    const pick = async (id) => { await chip.click(); await page.click(`#pop [data-id=${id}]`); };
    const flag = (change) => page.evaluate((c) => Object.assign(demo.flags, c), change);
    const quiet = () => page.waitForFunction(() => !document.querySelector('#dockNote').textContent);
    await go(page, 's4', '导出');
    // 没有提醒就只换。
    await pick('haiku'); await page.locator('[data-key=ctl-model]', { hasText: 'Haiku' }).waitFor();
    assert.match(await page.textContent('#dockSay'), /模型已换成 Haiku 5\.5/); await quiet();
    assert.equal(await page.locator('.ctl[data-kind=effort]').count(), 0, '没有强度的模型不显示强度');
    // 有提醒：不再问，换好以后说一声，不当成出错。
    await flag({ reread: true });
    await pick('sonnet');
    await note.getByText('已换到 Sonnet 5.6。下次回复会重读之前的对话，可能慢一些、多用一些额度。').waitFor();
    assert.equal(await page.locator('#ask').count(), 0);
    assert.equal(await note.locator('[role=alert]').count(), 0);
    assert.equal((await page.innerText('.ctl[data-kind=effort]')).replace(/\s+/g, ' ').trim(), '推理 高', '换回来显示真实档位');
    assert.equal((await log(page, 'set')).length, 2, '只换一次');
    await shot('D1 换好并提醒重读');
    // 终端里的框刚关掉、状态变了一下，说明还在；再换一次没有提醒就收起。
    await page.evaluate(() => { demo.patch('s4', { state: 'waiting' }); demo.patch('s4', { state: 'idle' }); });
    await page.waitForTimeout(100); await note.getByText('已换到 Sonnet 5.6').waitFor();
    await flag({ reread: false }); await pick('haiku'); await quiet();

    // 要用户自己选：只带他去终端，不显示弹窗内容，不给重试，模型不变。
    await flag({ choice: true });
    const choose = async () => { await pick('opus'); await note.getByText('换模型前需要你自己选一下').waitFor(); };
    await choose(); await page.waitForTimeout(100);
    assert.deepEqual(await note.locator('.do button').allInnerTexts(), ['去选'], '不被“它在等你确认”盖掉');
    assert.match(await chip.innerText(), /Haiku/); assert.equal(await page.locator('#ask').count(), 0);
    assert.equal(await page.getAttribute('#input', 'placeholder'), '先选好模型再继续');
    assert.equal(await page.locator('#stop').isVisible(), false, '没有任务在跑，不给停止');
    // 写了也先不发，字留着；选完就能发。
    await page.fill('#input', '接着做');
    assert.ok(await page.locator('#send').isVisible()); assert.ok(await page.isDisabled('#send'));
    await page.press('#input', 'Enter'); await page.press('#input', 'Meta+Enter'); await page.waitForTimeout(100);
    assert.equal(await page.inputValue('#input'), '接着做'); await note.getByText('去选').waitFor();
    assert.equal((await log(page, 'written')).length, 0);
    await page.fill('#input', '');
    await shot('D2 要自己选');
    // 长会话会连着弹两个框，中间闪一下空闲；读到的当前模型也可能变一下。说明都不能丢。
    await page.evaluate(async () => {
      demo.patch('s4', { state: 'idle' }); await new Promise((ok) => { setTimeout(ok, 200); }); demo.patch('s4', { state: 'waiting' });
    });
    await page.waitForTimeout(100); assert.deepEqual(await note.locator('.do button').allInnerTexts(), ['去选'], '闪一下空闲');
    await page.evaluate(() => { const { controls } = demo.records.get('s4'); demo.patch('s4', { controls: { ...controls, model: { ...controls.model, current: 'sonnet' } } }); });
    await page.waitForTimeout(100); assert.deepEqual(await note.locator('.do button').allInnerTexts(), ['去选'], '读到别的型号');
    await page.evaluate(() => { const { controls } = demo.records.get('s4'); demo.patch('s4', { controls: { ...controls, model: { ...controls.model, current: 'haiku' } } }); });
    // 去终端再回来，还没选：说明还在。
    await note.getByText('去选').click();
    await page.locator('#bar [data-do=view][data-id=term][aria-pressed=true]').waitFor();
    await page.click('#bar [data-do=view][data-id=chat]'); await note.getByText('去选').waitFor();
    // 切回时先显示上一次的提示。等 session.open 建立新绑定，再模拟终端选完。
    await page.locator('#input:enabled').waitFor();
    // 选了不换：框没了，说明收起，模型不变。
    await page.evaluate(() => demo.patch('s4', { state: 'idle' })); await quiet();
    assert.match(await chip.innerText(), /Haiku/);
    await page.locator('#input[placeholder="继续对话"]:enabled').waitFor();
    await page.fill('#input', '能发了'); assert.ok(await page.isEnabled('#send')); await page.fill('#input', '');
    // 选了要换：按钮自己更新。
    await choose();
    await page.evaluate(() => { const { controls } = demo.records.get('s4'); demo.patch('s4', { state: 'idle', controls: { ...controls, model: { ...controls.model, current: 'opus' } } }); });
    await page.locator('[data-key=ctl-model]', { hasText: 'Opus' }).waitFor(); await quiet();
    // 等结果时换到别的会话，不在那边说。
    await flag({ choice: false, reread: true, setLag: 900 });
    await pick('sonnet'); await go(page, 'r1', '冰箱');
    await page.waitForFunction(() => demo.log.filter(([n]) => n === 'set').length === 6);
    await page.waitForTimeout(100);
    assert.ok(!(await note.innerText()).includes('已换到'));
  });

  test('上下文用量和压缩；没有能力的会话不显示入口', async ({ page }) => {
    await go(page, 's4', '导出');
    await page.click('[data-key=ctl-usage]');
    assert.match(await page.innerText('#pop'), /已用 48%[\s\S]*96\.3K \/ 200K/);
    // 总量只是约数时要说明。
    await page.keyboard.press('Escape');
    await page.evaluate(() => { const { controls } = demo.records.get('s4'); demo.patch('s4', { controls: { ...controls, usage: { ...controls.usage, approximate: true } } }); });
    await page.click('[data-key=ctl-usage]');
    assert.match(await page.innerText('#pop'), /96\.3K \/ 约 200K/);
    await page.click('[data-do=compact]');
    await page.locator('#now', { hasText: '正在压缩上下文' }).waitFor();
    await page.waitForFunction(() => document.querySelector('[data-key=ctl-usage]').title.includes('7%'));
    await page.evaluate(() => demo.patch('s4', { controls: { can: {} } }));
    for (const s of ['#plus', '[data-key=ctl-usage]', '[data-key=ctl-mode]', '[data-key=ctl-effort]', '#stop']) if (s !== '#plus') assert.equal(await page.locator(`${s}:visible`).count(), 0, s);
    await page.click('#plus');
    assert.deepEqual(await page.locator('#pop .lbl').allInnerTexts(), ['引用项目里的文件']);
  });

  test('补全：@ 文件夹逐级进、键盘选、组字不抢、/ 命令只在开头', async ({ page, shot }) => {
    await tide(page);
    await go(page, 'g1', '文档写好了');
    await page.focus('#input');
    await page.keyboard.type('看看 @');
    await page.locator('.opt', { hasText: 'booking' }).waitFor();
    assert.equal(await page.getAttribute('#input', 'aria-activedescendant'), 'opt-0');
    await page.keyboard.type('services');
    await page.waitForFunction(() => document.querySelectorAll('.opt').length === 1);
    await shot('A9 引用文件');
    await page.evaluate(() => { const e = new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true }); document.querySelector('#input').dispatchEvent(e); });
    assert.equal(await page.inputValue('#input'), '看看 @services');
    await page.keyboard.press('Enter');
    assert.equal(await page.inputValue('#input'), '看看 @booking/services.py ');
    await page.keyboard.type('和 @boo');
    await page.locator('.opt', { hasText: 'booking' }).first().waitFor();
    await page.keyboard.press('Tab');
    await page.locator('.opt', { hasText: 'models.py' }).waitFor();
    assert.match(await page.inputValue('#input'), /和 @booking\/$/);
    await page.keyboard.press('Escape');
    assert.ok(await page.locator('#complete').isHidden());
    await page.evaluate(() => { demo.flags.failComplete = true; });
    await page.keyboard.type(' @');
    await page.getByText('没读到文件列表').waitFor();
    await page.click('[data-again]');
    await page.locator('.opt').first().waitFor();
    await page.keyboard.type('xyz');
    await page.getByText('没有匹配的文件').waitFor();
    await page.fill('#input', '');
    await page.keyboard.type('先 /re');
    assert.ok(await page.locator('#complete').isHidden(), '不在开头不弹');
    await page.fill('#input', '');
    await page.keyboard.type('/re');
    await page.locator('.opt', { hasText: '/review' }).waitFor();
    assert.deepEqual(await page.locator('.opt .nm').allInnerTexts(), ['/review', '/release-notes']);
    await shot('A10 命令和技能');
    await page.keyboard.press('Enter');
    await page.keyboard.type('只看 docs');
    await page.keyboard.press('Enter');
    await page.locator('.msg.user', { hasText: '/review 只看 docs' }).waitFor();
    assert.equal((await log(page, 'how'))[0][1].command, 'c3');
    await page.click('#stop');
    await page.fill('#input', '');
    assert.equal((await log(page, 'how')).length, 1, '没有发送');
  });

  const pickCommand = async (page, name) => { await page.focus('#input'); await page.keyboard.type(name); await page.locator('.opt', { hasText: name }).waitFor(); await page.keyboard.press('Enter'); };

  test('命令回执：压缩超时提醒不要重复点，普通消息沿用原说明', async ({ page }) => {
    await go(page, 's4', '导出');
    await page.evaluate(() => { demo.flags.delivery = 'uncertain'; });
    await pickCommand(page, '/compact');
    await page.keyboard.press('Enter');
    await page.click('#ask [value=yes]');
    await page.getByText('命令已送出，还没看到结果，请先看终端，不要重复点').waitFor();
    assert.equal((await log(page, 'send')).length, 1);
    await page.fill('#input', '普通消息');
    await page.keyboard.press('Enter');
    await page.getByText('未确认是否发出，文字可能还在终端输入框。打开终端核对，不要重复发送').waitFor();
  });

  test('命令 1：要先说清楚的，发送时才问；取消不丢字，同意只管这一次', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    await pickCommand(page, '/compact');
    assert.equal(await page.locator('#ask').count(), 0, '选中时还没写完，不问');
    await page.keyboard.type('保留接口约定');
    await page.keyboard.press('Enter');
    await page.locator('#ask', { hasText: '发送 /compact？' }).getByText('之后它只记得摘要里的内容').waitFor();
    await shot('J1 命令先确认');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('#ask') && document.activeElement.id === 'input');
    assert.equal(await page.inputValue('#input'), '/compact 保留接口约定');
    assert.equal((await log(page, 'send')).length, 0);
    await page.click('#send');
    await page.click('#ask [value=yes]');
    await page.locator('.msg.user', { hasText: '/compact 保留接口约定' }).waitFor();
    assert.deepEqual((await log(page, 'how')).map((x) => x[1].command), ['c1']);
    // 选了命令又改成普通的话，就不问。
    await page.click('#stop');
    await page.waitForFunction(() => document.querySelector('#stop').hidden);
    await pickCommand(page, '/compact');
    await page.fill('#input', '说说进度');
    await page.keyboard.press('Enter');
    await page.locator('.msg.user', { hasText: '说说进度' }).waitFor();
    assert.equal(await page.locator('#ask').count(), 0);
  });

  test('命令 2：有对应选择的直接打开菜单；换不了的、只能在终端用的，问过再去', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    await page.focus('#input');
    await page.keyboard.type('/');
    await page.locator('.opt', { hasText: '/login' }).getByText('到终端用').waitFor();
    await shot('J2 命令列表');
    await page.keyboard.press('Escape');
    // 后面写好的字留着，只去掉命令。
    await page.fill('#input', '');
    await page.fill('#input', ' 写好的后半句');
    await page.evaluate(() => document.querySelector('#input').setSelectionRange(0, 0));
    await pickCommand(page, '/model');
    await page.locator('#pop [data-do=ctl-set][data-to=model]').first().waitFor();
    assert.equal(await page.inputValue('#input'), ' 写好的后半句');
    await page.keyboard.press('Escape');
    // 用鼠标点也一样打开，不会一闪就关。
    await page.fill('#input', '');
    await page.focus('#input'); await page.keyboard.type('/mod');
    await page.click('.opt');
    await page.waitForTimeout(150);
    assert.ok(await page.locator('#pop [data-do=ctl-set][data-to=model]').first().isVisible());
    await page.keyboard.press('Escape');
    // 窄窗口里从合在一起的按钮打开。
    await page.setViewportSize({ width: 520, height: 800 });
    await pickCommand(page, '/model');
    await page.locator('#pop [data-do=ctl-set][data-to=model]').first().waitFor();
    await page.keyboard.press('Escape');
    await page.setViewportSize({ width: 1440, height: 900 });
    // 现在换不了：不打开空菜单，问要不要去终端。
    await page.evaluate(() => { const { controls } = demo.records.get('s4'); demo.patch('s4', { controls: { ...controls, model: { ...controls.model, settable: false } } }); });
    await pickCommand(page, '/model');
    await page.locator('#ask', { hasText: '到终端里用 /model？' }).waitFor();
    await page.click('#ask [value=no]');
    await page.waitForFunction(() => !document.querySelector('#ask') && document.activeElement.id === 'input');
    await pickCommand(page, '/login');
    await page.locator('#ask', { hasText: '换登录的账号，会影响所有会话。牧云不会替你输入' }).waitFor();
    await shot('J3 去终端');
    await page.click('#ask [value=yes]');
    await page.locator('#bar [data-id=term][aria-pressed=true], #bar [data-id=term][aria-selected=true]').waitFor();
    assert.equal((await log(page, 'send')).length, 0, '什么都没有发送');
  });

  test('用鼠标取消确认弹窗后，光标回到原处，接着打字有反应', async ({ page }) => {
    await go(page, 's4', '导出');
    for (const kind of ['ask', 'sheet']) {
      await page.fill('#input', '前后');
      await page.evaluate(async (k) => { document.querySelector('#input').setSelectionRange(1, 1); (await import('app/js/dialog.js'))[k]({ title: '试一下', action: '好', html: '' }); }, kind);
      await page.click(kind === 'ask' ? '#ask [value=no]' : '#ask header button');
      await page.waitForFunction(() => !document.querySelector('#ask'));
      await page.keyboard.type('abc'); // 要用普通按键，直接插入文字的方式测不出来
      await page.waitForFunction(() => document.querySelector('#input').value === '前abc后');
    }
  });

  test('换模型 3：没换成、终端没清干净、不确定，各说各的；重试只在能重试时给', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    const note = page.locator('#dockNote');
    const set = async (label) => { await page.click('[data-key=ctl-model]'); await page.locator('#pop .row', { hasText: label }).click(); };
    const shown = () => page.innerText('[data-key=ctl-model]');
    const flag = (change) => page.evaluate((c) => Object.assign(demo.flags, c), change);
    const buttons = () => note.locator('.link').allInnerTexts();
    const was = await shown();
    await flag({ unset: { reason: 'retry' } }); // 没带 controls：保留上次的值，不当成不确定
    await set('Sonnet');
    await note.getByText('没有换成，还是原来的模型。').waitFor();
    assert.deepEqual(await buttons(), ['重试']);
    assert.equal(await shown(), was);
    await shot('R1 没有换成');
    await flag({ unset: { reason: 'terminal_not_clean' } });
    await note.getByText('重试').click();
    await note.getByText('终端里还有没清掉的内容').waitFor();
    assert.deepEqual(await buttons(), ['打开终端']);
    for (const code of ['timeout', 'internal']) {
      await flag({ unset: null, setFail: code });
      await set('Sonnet');
      await note.getByText('不确定模型有没有换成').waitFor();
      assert.ok(!/还是原来的|没有改动/.test(await note.innerText()));
      await page.click('[data-do=note-close]');
    }
    await flag({ setFail: null, unset: { reason: 'retry' } });
    await set('Sonnet');
    await note.getByText('重试').waitFor();
    await flag({ unset: null });
    await note.getByText('重试').click();
    await page.waitForFunction(() => document.querySelector('[data-key=ctl-model]').textContent.includes('Sonnet'));
    await page.waitForFunction(() => !document.querySelector('#dockNote').textContent);
    // 会放开权限的，重试时照样先问。
    await flag({ unset: { reason: 'retry' } });
    await page.click('[data-key=ctl-mode]'); await page.locator('#pop .row', { hasText: '跳过所有确认' }).click(); await page.click('#ask [value=yes]');
    await note.getByText('没有换成，还是原来的模式。').waitFor();
    await note.getByText('重试').click();
    await page.locator('#ask').waitFor(); await page.click('#ask [value=no]');
    assert.equal((await log(page, 'set')).length, 7);
  });

  test('命令 4：技能写进去的和菜单里的名字可以不同；命令只能排队，不能插话，要在一行里', async ({ page }) => {
    await go(page, 't1', '缺测');
    const how = () => log(page, 'how').then((x) => x.map((y) => y[1].command));
    await page.evaluate(() => { const r = demo.records.get('t1'); demo.patch('t1', { state: 'running', controls: { ...r.controls, can: { ...r.controls.can, queue: true, steer: true, slash: true } } }); });
    await page.evaluate(async () => { (await import('app/js/store.js')).store.setPref({ busyDelivery: 'steer' }); });
    await page.fill('#input', '先看看');
    const label = (name) => page.waitForFunction((n) => document.querySelector('#send').getAttribute('aria-label') === n, name);
    await label('立即插话');
    await page.fill('#input', '');
    await pickCommand(page, '/skill:tidy');
    assert.equal(await page.inputValue('#input'), '$tidy ');
    await label('排队');
    assert.ok(await page.isHidden('#sendHow'));
    // 换行不行，说清楚，内容还在。
    await page.fill('#input', '$tidy docs\n还有 src');
    await page.click('#send');
    await page.getByText('命令要写在一行里').waitFor();
    assert.equal(await page.inputValue('#input'), '$tidy docs\n还有 src');
    // 改成别的字就不算这条命令了。
    await page.fill('#input', '$tidyup docs');
    await label('立即插话');
    await page.fill('#input', '$tidy docs');
    await label('排队');
    await page.keyboard.press('Meta+Enter');
    // 临时行先于 mock 的入队回执出现；等可撤回再模拟命令失效。
    await page.locator('.queue-row', { hasText: '$tidy docs' }).getByRole('button', { name: /^撤回/ }).waitFor();
    assert.deepEqual(await how(), ['s3']);
    // 轮到它时命令已经变了：说明原因，撤回后要重新选。
    await page.evaluate(() => { demo.patch('t1', { state: 'idle' }); demo.pause('t1', 'option_gone'); });
    await page.getByText('已暂停：命令有变动，撤回后重新选择').waitFor();
    await page.locator('.queue-row', { hasText: '$tidy docs' }).getByRole('button', { name: /^撤回/ }).click();
    await page.getByText('重新输入 / 选一次').waitFor();
    assert.equal(await page.inputValue('#input'), '$tidy docs');
    assert.equal(await page.evaluate(async () => (await import('app/js/chat/drafts.js')).draftOf('t1').command), undefined);
  });

  test('命令 3：另开会话的去新会话页；新会话页里也先问再发', async ({ page }) => {
    await go(page, 's4', '导出');
    await pickCommand(page, '/clear');
    await page.getByText('要做什么？').waitFor();
    assert.match(await page.locator('[data-key=pick-project]').innerText(), /图书馆预约/);
    await pickCommand(page, '/clear');
    await page.getByText('这里就是新会话').waitFor();
    await pickCommand(page, '/login');
    await page.getByText('/login 要在会话的终端里用').waitFor();
    await pickCommand(page, '/compact');
    await page.keyboard.press('Enter');
    await page.locator('#ask', { hasText: '发送 /compact？' }).waitFor();
    await page.keyboard.press('Escape');
    assert.equal((await page.inputValue('#input')).trim(), '/compact');
    assert.equal((await log(page, 'send')).length, 0);
  });

  test('↑ 取回以前发过的话，不盖掉写了一半的内容', async ({ page }) => {
    await page.click('[data-act=allow]');
    await page.focus('#input');
    await page.keyboard.press('ArrowUp');
    assert.equal(await page.inputValue('#input'), '用第一种，把测试也补上。');
    await page.keyboard.press('ArrowUp');
    assert.match(await page.inputValue('#input'), /^两个人同时点/);
    await page.keyboard.press('ArrowUp');
    assert.match(await page.inputValue('#input'), /^两个人同时点/);
    await page.keyboard.press('ArrowDown'); await page.keyboard.press('ArrowDown');
    assert.equal(await page.inputValue('#input'), '');
    await page.keyboard.type('写了一半');
    await page.keyboard.press('ArrowUp');
    assert.equal(await page.inputValue('#input'), '写了一半');
  });

  test('附件：粘贴、拖入、删除、放大、随消息发出，文件夹改用 @', async ({ page, shot }) => {
    await tide(page);
    const give = (type, files, folder) => page.evaluate(([t, list, dir, png]) => {
      const dt = new DataTransfer();
      for (const [name, mime] of list) dt.items.add(new File([mime.startsWith('image/') ? Uint8Array.from(atob(png), (c) => c.charCodeAt(0)) : 'hello'], name, { type: mime }));
      const e = t === 'paste' ? new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }) : new DragEvent(t, { dataTransfer: dt, bubbles: true, cancelable: true });
      if (dir) Object.defineProperty(e.dataTransfer.items[0], 'webkitGetAsEntry', { value: () => ({ isDirectory: true }) });
      document.querySelector(t === 'paste' ? '#input' : '#scroll').dispatchEvent(e);
    }, [type, files, folder, PNG]);
    await give('paste', [['截图.png', 'image/png']]);
    await give('dragover', [['a.txt', 'text/plain']]);
    assert.ok(await page.locator('.body.drop').count());
    await give('drop', [['记录.txt', 'text/plain'], ['图二.png', 'image/png']]);
    await page.waitForFunction(() => document.querySelectorAll('.thumb').length === 2 && !document.querySelector('.thumb.loading'));
    await page.getByText('“记录.txt”没有添加：只能发 PNG、JPEG 和 WebP 图片。').waitFor();
    assert.equal(await page.locator('.body.drop').count(), 0);
    await shot('A11 附件');
    await page.click('.thumb img >> nth=0');
    assert.ok(await page.locator('#zoom img').isVisible());
    await page.keyboard.press('Escape');
    await page.click('[aria-label="移除 图二.png"]');
    assert.equal((await log(page, 'discard')).length, 1);
    await give('paste', [['图三.png', 'image/png']]);
    await page.waitForFunction(() => document.querySelectorAll('.thumb').length === 2 && !document.querySelector('.thumb.loading'));
    await page.press('#input', 'Enter');
    await page.waitForFunction(() => document.querySelectorAll('.msg.user .shot').length === 2);
    await page.click('#stop');
    if (await page.evaluate(() => Boolean(DataTransferItem.prototype.webkitGetAsEntry))) {
      await page.evaluate(() => { DataTransferItem.prototype.webkitGetAsEntry = () => ({ isDirectory: true }); });
      await give('drop', [['夹子', '']]);
      await page.getByText('文件夹不能当附件，可以输入 @ 引用它').waitFor();
    }
  });

  test('只能取一次的图片：切走再回来、发出后都还在', async ({ page }) => {
    await page.click('#plus'); await page.click('#pop [data-do=attach]');
    const drawn = (sel) => page.waitForFunction((s) => document.querySelector(s)?.width > 0 && document.querySelector(s).height === 1, sel);
    await drawn('.thumb canvas');
    await page.click('.agent[data-id=two]');
    await page.waitForFunction(() => !document.querySelector('.thumb'));
    await page.click('.agent[data-id=one]');
    await drawn('.thumb canvas');
    await page.click('#send');
    await drawn('.msg.user .shot canvas');
    assert.equal(await page.evaluate(() => fetches()), 1, '只取了一次');
    assert.deepEqual(await page.evaluate(() => sent[0].attachments), ['f1']);
  }, { init: [onceHost, PNG] });

  test('新会话：选模型和危险模式随首句带上，换 agent 换选项', async ({ page, shot }) => {
    await page.click('#newBtn');
    await page.click('[data-key=ag-cc101]');
    await page.locator('[data-key=ctl-model]', { hasText: 'Opus' }).waitFor();
    await page.click('[data-key=ctl-model]'); await page.click('#pop [data-id=sonnet]');
    await page.click('[data-key=ctl-mode]'); await page.click('#pop [data-id=all]'); await page.click('#ask [value=yes]');
    await page.focus('#input'); await page.keyboard.type('给首页加个日历');
    await shot('A12 新会话');
    await page.click('[data-key=ag-pi]');
    await page.locator('[data-key=ctl-model]', { hasText: 'Sonnet 5.6' }).waitFor();
    assert.equal(await page.locator('[data-key=ctl-mode]').count(), 0);
    await page.click('[data-key=ag-cc101]');
    await page.press('#input', 'Enter');
    await page.locator('.msg.user', { hasText: '日历' }).waitFor();
    assert.deepEqual(JSON.parse(JSON.stringify((await log(page, 'create'))[0][1])), { model: 'sonnet', mode: 'all', confirm: true });
  });

  test('刚切回聊天就点：等会话核对好再做，只做一次；走开就算了', async ({ page }) => {
    const back = async (lag) => {
      await page.click('#bar [data-id=term]'); await page.locator('#term').waitFor();
      await page.evaluate((n) => { demo.flags.openLag = n; }, lag);
      await page.click('#bar [data-id=chat]'); await page.locator('[data-key=ctl-model]').waitFor();
    };
    const pick = async (id) => { await page.click('[data-key=ctl-model]'); await page.click(`#pop [data-id=${id}]`); };
    const sets = () => log(page, 'set');
    await go(page, 's4', '导出');
    await back(1200); await pick('sonnet');
    assert.equal((await sets()).length, 0, '还没核对好，先不换');
    await page.locator('[data-key=ctl-model][aria-disabled=true]').waitFor(); // 看得出正在换
    await page.locator('[data-key=ctl-model]', { hasText: 'Sonnet' }).waitFor();
    assert.equal((await sets()).length, 1);
    // 等的时候那一项没有了：说明，不换。
    await back(1200); await pick('haiku');
    await page.evaluate(() => { const { controls } = demo.records.get('s4'); demo.patch('s4', { controls: { ...controls, model: { ...controls.model, options: controls.model.options.filter((o) => o.id !== 'haiku') } } }); });
    await page.getByText('这个模型现在选不了，没有切换').waitFor();
    // 没等到就去了别的会话：不再换。
    await back(3500); await pick('opus'); await page.evaluate(() => { demo.flags.openLag = 0; }); // 留足时间，机器慢时也要赶在核对好之前点到
    await go(page, 'r1', '冰箱'); await page.waitForTimeout(3700);
    assert.equal((await sets()).length, 1);
    // 停止也一样。
    await back(900); await page.click('#stop');
    await page.waitForFunction(() => demo.records.get('r1').session.state !== 'running');
  });

  test('强度用中文 2：新会话不知道默认是哪一档，写“默认”并说明由谁决定；没读到才说没读到', async ({ page, shot }) => {
    await page.click('#newBtn'); await page.click('[data-key=ag-cc101]');
    const effort = page.locator('#ctlRight .wide [data-kind=effort]');
    const says = (text) => page.waitForFunction((t) => (document.querySelector('#ctlRight .wide [data-kind=effort]')?.textContent.replace(/\s+/g, ' ').trim() || '') === t, text);
    await says('推理 高（默认）');
    // 宿主给的样子：有档位，没有 current、default。
    const give = (change) => page.evaluate(async (c) => {
      const { newControlsOf } = await import('app/mock/agents.js'); const got = newControlsOf('cc101');
      const { current, default: _, ...rest } = got.effort;
      demo.emit('source.controls', { source: 'cc101', projectId: 'seat', controls: { ...got, effort: { ...rest, ...c } } });
    }, change);
    await give({}); await says('推理 默认');
    assert.equal(await effort.getAttribute('aria-label'), '推理强度：默认，由 cc101 自己决定');
    await effort.click();
    const rows = () => page.locator('#pop [role=menuitemradio]').evaluateAll((l) => l.map((b) => [b.innerText.replace(/\s+/g, ' ').trim(), b.getAttribute('aria-checked')].join()));
    assert.deepEqual(await rows(), ['默认 由 cc101 自己决定,true', '低,false', '中,false', '高,false', '最高,false']);
    await shot('F5 强度默认'); await page.keyboard.press('Escape');
    // 没有强度的模型不显示；换回来还是默认。
    const model = async (id) => { await page.click('[data-key=ctl-model]'); await page.click(`#pop [data-id=${id}]`); };
    await model('haiku'); await effort.waitFor({ state: 'detached' });
    await model('sonnet'); await says('推理 默认');
    // 自己选了就写选的；真给了档位用真的。
    const picks = () => page.evaluate(async () => (await import('app/js/store.js')).store.prefs.newPicks.cc101);
    await effort.click(); await page.click('#pop [data-id=low]'); await says('推理 低');
    assert.deepEqual(await picks(), { model: 'sonnet', effort: 'low' });
    // 选回默认：不再记着上次选的，切走再回来、列表重推都还是默认。
    await effort.click();
    assert.deepEqual((await rows()).slice(0, 2), ['默认 由 cc101 自己决定,false', '低,true']);
    await page.click('#pop [role=menuitemradio] >> nth=0'); await says('推理 默认');
    assert.deepEqual(await picks(), { model: 'sonnet' });
    await page.click('[data-key=ag-pi]'); await page.click('[data-key=ag-cc101]'); await says('推理 默认');
    await give({}); await page.waitForTimeout(50); await says('推理 默认');
    await page.evaluate(async () => { (await import('app/js/start.js')).forgetControls(); (await import('app/js/store.js')).store.setPref({ newPicks: {} }); });
    await says('推理 高（默认）');
    await give({ state: 'loading', options: [], settable: false }); await says('推理 正在读取');
    await give({ state: 'error', options: [], settable: false }); await says('推理 没读到');
    // 用默认时不替用户带强度。
    await give({}); await says('推理 默认'); await model('sonnet');
    await page.fill('#input', '开始'); await page.press('#input', 'Enter');
    await page.waitForFunction(() => demo.log.some((l) => l[0] === 'create'));
    assert.deepEqual(JSON.parse(JSON.stringify((await log(page, 'create'))[0][1])), { model: 'sonnet' });
  });

  test('强度用中文 4：从牧云新建又没选强度的，答完之前写“默认”；读到就用真的，答完还读不到才写未知', async ({ page, shot }) => {
    const says = (text) => page.waitForFunction((t) => document.querySelector('[data-key=ctl-effort]')?.innerText.replace(/\s+/g, ' ').trim() === t, text);
    // 宿主没读到强度时的样子。
    const patch = (more = {}) => page.evaluate((m) => {
      const r = [...demo.records.values()].at(-1); r.run = null; const { controls } = r, { current, ...effort } = controls.effort;
      demo.patch(r.session.id, { controls: { ...controls, effort: { ...effort, ...m.effort } }, ...(m.done ? { state: 'idle', activity: null, ops: [{ op: 'upsert', message: { id: 'a1', role: 'assistant', state: 'done', blocks: [{ id: 'x', type: 'text', md: '好了' }] } }] } : {}) });
    }, more);
    const make = async (effort) => {
      await page.evaluate(() => { demo.flags.effortUnread = true; });
      await page.click('#newBtn'); await page.click('[data-key=ag-cc101]'); await page.locator('#ctlRight [data-key=ctl-effort]').waitFor();
      if (effort) { await page.click('[data-key=ctl-effort]'); await page.click(`#pop [data-id=${effort}]`); }
      const had = await page.evaluate(() => demo.records.size);
      await page.fill('#input', '开始'); await page.press('#input', 'Enter');
      await page.waitForFunction((n) => demo.records.size > n, had); await page.locator('#log').waitFor(); await page.locator('[data-key=ctl-effort]').waitFor();
    };
    await make(); await patch(); await says('推理 默认');
    const effort = page.locator('[data-key=ctl-effort]');
    assert.equal(await effort.getAttribute('aria-label'), '推理强度：默认，由 cc101 自己决定');
    await effort.click(); await page.locator('#pop .why', { hasText: '新建时没有选，由 cc101 自己决定。选一项会直接换过去。' }).waitFor();
    assert.deepEqual((await page.locator('#pop [role=menuitemradio]').allInnerTexts()).map((t) => t.trim()), ['低', '中', '高', '最高'], '不多一项“默认”');
    await shot('F7 新建后默认'); await page.keyboard.press('Escape');
    // 答完了还读不到：先等一下，再说未知。
    await patch({ done: true }); await page.waitForTimeout(300); await says('推理 默认'); await says('推理 未知');
    // 读到就是真的；以后又读不到也不再说默认。
    await make(); await patch(); await says('推理 默认');
    await patch({ effort: { current: 'low' } }); await says('推理 低');
    await patch(); await says('推理 未知');
    // 选过强度的，读不到不冒充默认。
    await make('low'); await patch(); await says('推理 未知');
  });

  test('模型列表 6：重名的标出来源，不重名的不标；能按来源搜；没读到现在用的写未知', async ({ page, shot }) => {
    await go(page, 'r1', '冰箱');
    const give = (current) => page.evaluate((c) => {
      const { controls } = demo.records.get('r1');
      const options = [['jia', 'gemini-4-neon'], ['jia', 'gemini-4-carbon'], ['jia', '独有甲'], ['yi', 'gemini-4-neon'], ['yi', 'gemini-4-carbon'], ...[1, 2, 3, 4, 5].map((n) => ['yi', `其他 ${n}`])].map(([group, label]) => ({ id: `${group}/${label}`, group, label, ...(label === '其他 1' ? { note: '快' } : {}) }));
      const { current: _, ...model } = controls.model;
      demo.patch('r1', { controls: { ...controls, model: { ...model, options, ...(c ? { current: c } : {}) } } });
    }, current);
    const button = page.locator('[data-key=ctl-model]');
    await give('yi/gemini-4-neon');
    await page.locator('[data-key=ctl-model][aria-label="模型：gemini-4-neon，来自 yi"]').waitFor();
    await button.click();
    const rows = () => page.locator('#pop [data-do=ctl-set]:visible').evaluateAll((l) => l.map((b) => [b.querySelector('.cut').textContent, b.querySelector('small')?.textContent || '', b.getAttribute('aria-checked')].join('|')));
    assert.deepEqual((await rows()).slice(0, 6), ['gemini-4-neon|jia|false', 'gemini-4-carbon|jia|false', '独有甲||false', 'gemini-4-neon|yi|true', 'gemini-4-carbon|yi|false', '其他 1|快|false']);
    await shot('M9 重名标来源');
    await page.keyboard.type('carbon'); await page.waitForFunction(() => [...document.querySelectorAll('#pop [data-do=ctl-set]')].filter((b) => b.getClientRects().length).length === 2);
    await page.keyboard.press('Escape'); if (await page.locator('#pop').isVisible()) await page.keyboard.press('Escape');
    await give();
    await page.waitForFunction(() => document.querySelector('[data-key=ctl-model]').innerText.replace(/\s+/g, ' ').trim() === '模型 未知');
    await button.click(); await page.locator('#pop .why').waitFor();
    // 搜不到时照常说没有匹配。
    await page.keyboard.type('zzz'); await page.getByText('没有匹配的选项').waitFor();
  });

  test('强度用中文 3：知道真实默认档就标在那一档上，不另列；选回它也不带；已有会话没有这一项', async ({ page }) => {
    await page.click('#newBtn'); await page.click('[data-key=ag-codex]');
    const says = (text) => page.waitForFunction((t) => document.querySelector('#ctlRight .wide [data-kind=effort]')?.textContent.replace(/\s+/g, ' ').trim() === t, text);
    const names = () => page.locator('#pop [role=menuitemradio]').evaluateAll((l) => l.map((b) => b.innerText.replace(/\s+/g, ' ').trim()));
    const pick = async (kind, id) => { await page.click(`[data-key=ctl-${kind}]`); await page.click(`#pop [data-id="${id}"]`); };
    await says('推理 中（默认）');
    await pick('model', 'large'); await says('推理 高（默认）');
    await page.click('[data-key=ctl-effort]');
    assert.deepEqual(await names(), ['低', '中', '高（默认）', '最高'], '默认跟着模型走，只标一处'); await page.keyboard.press('Escape');
    await pick('effort', 'low'); await says('推理 低');
    await pick('effort', 'high'); await says('推理 高（默认）');
    assert.deepEqual(await page.evaluate(async () => (await import('app/js/store.js')).store.prefs.newPicks.codex), { model: 'large' });
    await page.fill('#input', '开始'); await page.press('#input', 'Enter');
    await page.waitForFunction(() => demo.log.some((l) => l[0] === 'create'));
    assert.deepEqual(JSON.parse(JSON.stringify((await log(page, 'create'))[0][1])), { model: 'large' });
    await go(page, 's4', '导出'); await page.click('[data-key=ctl-effort]');
    assert.ok(!(await names()).join().includes('默认'));
  });

  test('模型列表 1：名字和版本号完整，当前项打勾，读取中和没读到都说清', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    const chip = page.locator('.ctl[data-kind=model]');
    const give = (model, extra = {}) => page.evaluate(([m, x]) => { const { controls } = demo.records.get('s4'); demo.patch('s4', { controls: { ...controls, model: m, ...x } }); }, [model, extra]);
    const says = (text) => page.waitForFunction((t) => document.querySelector('.ctl[data-kind=model]').textContent.replace(/\s+/g, ' ').trim() === t, text);
    const long = '供应商很长的名字 Extended Reasoning Opus 5.6（一百万上下文，长文预览版）';
    await give({ settable: true, current: 'a', options: [{ id: 'a', label: long }, { id: 'b', label: 'Opus 5.5' }, { id: 'c', label: 'Sonnet 5.6', note: '日常使用' }] });
    await says(long);
    const cut = await page.evaluate(() => { const v = document.querySelector('.ctl[data-kind=model] .ver'); const c = v.closest('.ctl').getBoundingClientRect(), r = v.getBoundingClientRect(); return { text: v.textContent, whole: v.scrollWidth <= v.clientWidth + 1 && r.left >= c.left && r.right <= c.right, wide: c.width }; });
    assert.equal(cut.text, 'Opus 5.6');
    assert.ok(cut.whole && cut.wide <= 260, `版本号要完整 ${JSON.stringify(cut)}`);
    assert.equal(await chip.getAttribute('title'), `模型：${long}`);
    await chip.click();
    assert.deepEqual(await page.locator('#pop [data-do=ctl-set]').evaluateAll((l) => l.map((b) => [b.dataset.id, b.ariaChecked, b.scrollWidth <= b.clientWidth && [...b.querySelectorAll('.cut')].every((n) => n.scrollWidth <= n.clientWidth)])), [['a', 'true', true], ['b', 'false', true], ['c', 'false', true]]);
    await shot('M1 长名字');
    await page.keyboard.press('Escape');

    await give({ state: 'loading', settable: false, options: [] });
    await says('模型 正在读取');
    assert.equal(await page.locator('button.ctl[data-kind=model]').count(), 0, '读取中点不开');
    await shot('M2 正在读取');
    await give({ state: 'error', settable: false, options: [], current: 'x', currentLabel: 'Fable 5.2' });
    await says('Fable 5.2');
    await chip.click();
    await page.locator('#pop', { hasText: '这次没读到模型的选项' }).waitFor();
    assert.equal(await page.locator('#pop [data-do=ctl-set]').count(), 0, '不拿别的名字顶替');
    await shot('M3 没读到');
    await page.waitForTimeout(450);
    assert.equal(await page.locator('#pop [data-do=ctl-retry]').count(), 1, '不自己换成列表，免得点错');
    await page.evaluate(() => { demo.flags.sourceLag = 1200; });
    await page.click('#pop [data-do=ctl-retry]');
    await page.waitForFunction(() => !document.querySelector('button.ctl[data-kind=model]'));
    await says('Opus 5.6');
    // 重试还是没读到：照旧说明，不留在“正在读取”。
    await give({ state: 'error', settable: false, options: [] });
    await says('模型 没读到');
    await page.evaluate(() => { demo.flags.sourceLag = 0; demo.flags.sourceFail = 'unavailable'; });
    await chip.click(); await page.click('#pop [data-do=ctl-retry]');
    await page.waitForTimeout(500);
    await says('模型 没读到');
    // 现在用的不在可选的里面：照实列出来，也打勾。
    await give({ settable: true, current: 'old', currentLabel: 'Opus 5.5', options: [{ id: 'b', label: 'Opus 5.6' }] });
    await says('Opus 5.5');
    await chip.click();
    assert.equal(await page.locator('#pop [aria-checked=true]').count(), 1);
    assert.match(await page.locator('#pop [aria-checked=true]').innerText(), /Opus 5\.5/);
    await page.keyboard.press('Escape');
    // 没有强度可调的模型不占一个空位。
    await give({ settable: true, current: 'b', options: [{ id: 'b', label: 'Haiku 5.5', efforts: [] }] });
    await page.waitForFunction(() => !document.querySelector('[data-kind=effort]'));
  });

  test('模型列表 2：新会话页的选项一直在，默认写真实名字，读不到能重试', async ({ page, shot }) => {
    const bar = (kind) => page.evaluate((k) => document.querySelector(`#ctlRight [data-kind=${k}]`)?.textContent.replace(/\s+/g, ' ').trim(), kind);
    const says = (kind, text) => page.waitForFunction(([k, t]) => document.querySelector(`#ctlRight [data-kind=${k}]`)?.textContent.replace(/\s+/g, ' ').trim() === t, [kind, text]);
    await page.evaluate(() => { demo.flags.sourceLag = 900; });
    await page.click('#newBtn'); await page.click('[data-key=ag-codex]');
    assert.equal(await bar('model'), '模型 正在读取');
    assert.equal(await bar('effort'), '推理 正在读取');
    await shot('N1 正在读取');
    await says('model', '通用模型 6.3（默认）'); await says('effort', '推理 中（默认）');
    assert.ok(!(await page.innerText('.start')).includes('沿用'));
    await shot('N2 默认写真实名字');
    // 来回切十次，每次选项都在，也不串到别的 agent。
    await page.evaluate(() => { demo.flags.sourceLag = 60; });
    const first = { codex: '通用模型 6.3（默认）', pi: 'Sonnet 5.6（默认）', cc101: 'Opus 5.6（默认）' };
    for (let i = 0; i < 10; i++) for (const id of ['pi', 'cc101', 'codex']) {
      await page.evaluate((k) => document.querySelector(`[data-key=ag-${k}]`).click(), id);
      assert.ok([first[id], '模型 正在读取'].includes(await bar('model')), `${id} 第 ${i} 次：${await bar('model')}`);
    }
    for (const id of ['pi', 'cc101', 'codex']) { await page.click(`[data-key=ag-${id}]`); await says('model', first[id]); }
    // 强度跟着模型走；自己选过的、还能用的不动。
    const pick = async (kind, id) => { await page.click(`[data-key=ctl-${kind}]`); await page.click(`#pop [data-id="${id}"]`); };
    await pick('model', 'large'); await says('effort', '推理 高（默认）');
    await pick('model', 'small'); await says('effort', '推理 低（默认）');
    await page.click('[data-key=ctl-effort]');
    assert.deepEqual(await page.locator('#pop [data-do=ctl-set]').evaluateAll((l) => l.map((b) => b.dataset.id)), ['low', 'medium']);
    await page.click('#pop [data-id=medium]');
    await pick('model', 'large'); await says('effort', '推理 中');
    // 后台核对出变化：列表换新，选过的还在就留着。
    const push = (options) => page.evaluate(async (list) => {
      const projectId = demo.log.filter(([n]) => n === 'source.controls').at(-1)[3];
      const c = await demo.call('source.controls', { source: 'codex', projectId });
      demo.flags.newModels = [...c.model.options, ...list]; // 宿主以后也给这一份
      demo.emit('source.controls', { source: 'codex', projectId, controls: { ...c, model: { ...c.model, options: demo.flags.newModels } } });
    }, options);
    await push([{ id: 'new', label: '新模型 7.0', efforts: ['high'] }]);
    await page.waitForTimeout(50);
    await says('model', '大模型 6.3');
    await page.click('[data-key=ctl-model]');
    assert.equal(await page.locator('#pop [data-id=new]').count(), 1, '换成新列表');
    // 不支持原来的强度、又没有给默认档：不替用户选，创建时也不带。
    await page.click('#pop [data-id=new]');
    await says('effort', '推理 默认');
    assert.equal(await page.getAttribute('[data-key=ctl-effort]', 'aria-label'), '推理强度：默认，由 Codex 自己决定');
    await pick('model', 'large'); await pick('effort', 'medium');
    await page.fill('#input', '看看这个'); await page.click('#send');
    await page.waitForFunction(() => demo.log.some(([k]) => k === 'create'));
    assert.deepEqual(JSON.parse(JSON.stringify((await log(page, 'create'))[0][1])), { model: 'large', effort: 'medium' });
    assert.deepEqual(await log(page, 'set'), [], '不动别的会话');
  });

  test('模型列表 3：没读到要说明并能重试，记住上次选的，没读完就发送也不会用错', async ({ page, shot }) => {
    const says = (kind, text) => page.waitForFunction(([k, t]) => document.querySelector(`#ctlRight [data-kind=${k}]`)?.textContent.replace(/\s+/g, ' ').trim() === t, [kind, text]);
    const creates = () => log(page, 'create');
    await page.evaluate(() => { demo.flags.sourceFail = 'unavailable'; });
    await page.click('#newBtn'); await page.click('[data-key=ag-cc101]');
    await says('model', '模型 没读到');
    await page.click('[data-key=ctl-model]');
    await page.locator('#pop', { hasText: '直接发送会用它自己的默认值' }).waitFor();
    await shot('N3 没读到');
    await page.evaluate(() => { demo.flags.sourceFail = null; });
    await page.click('#pop [data-do=ctl-retry]');
    await says('model', 'Opus 5.6（默认）');
    assert.deepEqual((await log(page, 'source.controls')).at(-1).slice(0, 3), ['source.controls', 'cc101', true]);
    // 只有模型没读到：权限照样能选，重试后还在。
    await page.evaluate(() => { demo.flags.modelsUnread = true; });
    await page.click('[data-key=ag-pi]'); await says('model', '模型 没读到'); await says('effort', '推理 中（默认）');
    await page.evaluate(() => { demo.flags.modelsUnread = false; });
    await page.click('[data-key=ctl-model]'); await page.click('#pop [data-do=ctl-retry]');
    await says('model', 'Sonnet 5.6（默认）');
    await page.click('[data-key=ctl-model]'); await page.click('#pop [data-id="a/Opus 5.6"]');
    await says('model', 'Opus 5.6');
    // 换一个项目，上次选的跟着这个 agent 走；列表还没读完就发，等读完再建。
    await page.evaluate(() => { demo.flags.sourceLag = 1500; });
    await page.click('[data-key=pick-project]');
    await page.locator('#pop [aria-checked=false]').first().click();
    await says('model', '模型 正在读取');
    await page.fill('#input', '马上开始'); await page.press('#input', 'Enter');
    await page.waitForTimeout(300);
    assert.equal((await creates()).length, 0);
    await page.waitForFunction(() => demo.log.some(([k]) => k === 'create'));
    assert.equal((await creates())[0][1].model, 'a/Opus 5.6');
  });

  test('模型列表 4：打开菜单就在后台核对，开着也换成新的；选的没了不顶替', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    const asked = async (name) => (await log(page, name)).length;
    const ids = () => page.locator('#pop [data-do=ctl-set]').evaluateAll((l) => l.map((b) => b.dataset.id));
    const has = (id, n = 1) => page.waitForFunction(([x, k]) => document.querySelectorAll(`#pop [data-id="${x}"]`).length === k, [id, n]);
    const chip = page.locator('[data-key=ctl-model]');
    const models = (list) => page.evaluate((l) => { demo.flags.newModels = l; }, list);
    const opus = { id: 'opus', label: 'Opus 5.6' }, fresh = { id: 'new', label: '新模型 7.0' };
    await page.fill('#input', '写到一半');
    await page.waitForTimeout(200);
    assert.equal(await asked('controls.refresh'), 0, '不打开就不核对');
    await models([opus, fresh]);
    await page.evaluate(() => { demo.flags.sourceLag = 500; });
    await chip.click();
    assert.deepEqual(await ids(), ['opus', 'sonnet', 'haiku'], '先显示手上的');
    await has('new'); await has('haiku', 0);
    assert.equal(await page.evaluate(() => document.activeElement.dataset.id), 'opus', '键盘停的那一项不变');
    await shot('N4 开着就换新');
    await page.keyboard.press('Escape');
    // 连着开关只问一次；换别的菜单不问。
    await page.evaluate(() => { demo.log.length = 0; });
    // 开、关、开、关、开、关
    await page.evaluate(() => { for (let i = 0; i < 6; i++) document.querySelector('[data-key=ctl-model]').click(); });
    assert.equal(await page.locator('#pop').isVisible(), false);
    await page.click('[data-key=ctl-mode]'); await page.keyboard.press('Escape');
    assert.equal(await asked('controls.refresh'), 1);
    await page.waitForTimeout(600);
    // 没读到：列表照旧，不打扰。
    await page.evaluate(() => { demo.flags.sourceLag = 50; demo.flags.sourceFail = 'unavailable'; });
    await chip.click(); await page.waitForTimeout(200);
    assert.deepEqual(await ids(), ['opus', 'new']); assert.equal(await page.locator('#dockNote > *').count(), 0);
    // 等的时候换了模型，晚到的旧结果不盖回去；选的那个没有了：说明、更新列表，写着的不动。
    await page.evaluate(() => { demo.flags.sourceFail = null; demo.flags.setFail = 'option_gone'; });
    await models([opus]);
    await page.click('#pop [data-id=new]');
    await page.getByText('这个模型现在选不了，没有切换').waitFor();
    assert.equal(await page.inputValue('#input'), '写到一半');
    assert.match(await chip.innerText(), /Opus/);
    await page.waitForTimeout(150); await chip.click();
    assert.deepEqual(await ids(), ['opus']);
    await page.keyboard.press('Escape');
  });

  test('模型列表 5：新会话里选好的模型没有了，留着名字等用户重选，不发送', async ({ page, shot }) => {
    const says = (text) => page.waitForFunction((t) => document.querySelector('#ctlRight [data-kind=model]')?.textContent.replace(/\s+/g, ' ').trim() === t, text);
    const reads = async () => (await log(page, 'source.controls')).filter(([, s]) => s === 'codex').length;
    const creates = () => log(page, 'create');
    const note = page.locator('#dockNote', { hasText: '这个模型现在选不了，请重新选一个' });
    const main = { id: 'main', label: '通用模型 6.3' }, large = { id: 'large', label: '大模型 6.3' };
    await page.click('#newBtn'); await page.click('[data-key=ag-codex]'); await says('通用模型 6.3（默认）');
    // 再进这一页、打开菜单，各核对一次。
    let n = await reads();
    await page.click('[data-key=ag-pi]'); await page.click('[data-key=ag-codex]');
    await page.waitForTimeout(250); assert.equal(await reads(), n + 1);
    await page.click('[data-key=ctl-model]'); await page.waitForTimeout(250); assert.equal(await reads(), n + 2);
    await page.click('#pop [data-id=large]'); await says('大模型 6.3');
    await page.fill('#input', '看看这个');
    // 新列表里没有它了：名字留着，说清楚，点发送也不建。
    await page.evaluate((l) => { demo.flags.newModels = l; }, [main]);
    await page.click('[data-key=ctl-model]');
    await says('大模型 6.3（选不了）'); await note.waitFor();
    await page.locator('#pop', { hasText: '现在选不了，请选别的' }).waitFor();
    await shot('N5 选的没有了');
    await page.keyboard.press('Escape');
    await page.click('#send'); await page.waitForTimeout(300);
    assert.equal((await creates()).length, 0); await note.waitFor();
    assert.equal(await page.inputValue('#input'), '看看这个');
    // 又有了就恢复；创建时才被告知没有，同样不顶替。
    await page.evaluate((l) => { demo.flags.newModels = l; }, [main, large]);
    await page.click('[data-key=ctl-model]'); await says('大模型 6.3'); await page.keyboard.press('Escape');
    await page.evaluate((l) => { demo.flags.newModels = l; demo.flags.firstFail = { code: 'option_gone', hidden: true }; }, [main]);
    await page.click('#send'); await page.waitForFunction(() => demo.log.some(([k]) => k === 'create'));
    await says('大模型 6.3（选不了）'); await note.waitFor();
    assert.equal(await page.inputValue('#input'), '看看这个');
    // 重新选了就能发。
    await page.evaluate(() => { demo.flags.firstFail = null; });
    await page.click('[data-key=ctl-model]'); await page.click('#pop [data-id=main]');
    assert.equal(await note.count(), 0);
    await page.click('#send'); await page.waitForFunction(() => demo.log.filter(([k]) => k === 'create').length === 2);
    assert.equal((await creates())[1][1].model, 'main');
  });

  test('窄窗口：控制项收成一个按钮，子菜单可用，不溢出', async ({ page, shot }) => {
    await go(page, 's4', '导出');
    await page.setViewportSize({ width: 700, height: 800 });
    if (await page.locator('#win:not(.no-side)').count()) await page.click('#sideToggle');
    await page.setViewportSize({ width: 520, height: 800 });
    await page.locator('[data-key=ctl-all]').waitFor();
    assert.ok(await page.locator('[data-key=ctl-model]').isHidden());
    await page.waitForTimeout(250); // 等窗口尺寸变化的事件过去，它会关掉菜单
    await page.focus('[data-key=ctl-all]'); await page.keyboard.press('Enter');
    await page.keyboard.press('ArrowDown'); await page.keyboard.press('ArrowRight');
    assert.equal(await page.evaluate(() => document.activeElement.closest('#sub') && document.activeElement.innerText.trim()), '高');
    await shot('A13 窄窗口');
    await page.keyboard.press('ArrowUp'); await page.keyboard.press('Enter');
    await page.waitForFunction(() => demo.log.some(([k, kind, id]) => k === 'set' && kind === 'effort' && id === 'medium'));
    const over = await page.evaluate(() => { const c = document.querySelector('.composer').getBoundingClientRect(); return [...document.querySelectorAll('.composer .tools-row > *')].filter((n) => n.checkVisibility() && n.getBoundingClientRect().right > c.right).length; });
    assert.equal(over, 0);
  });
}
