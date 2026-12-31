// 历史图片的缩略与原图、工具的完整输出。由 run.mjs 载入。
import assert from 'node:assert/strict';

export function originalCases(test) {
  const open = async (page) => { await page.click('.agent[data-id=s4]'); await page.locator('#rows .msg', { hasText: '导出' }).first().waitFor(); };
  const asked = (page, kind) => page.evaluate((k) => demo.log.filter(([n]) => n === k).map((x) => x.slice(1)), kind);
  const thumb = (id) => `#rows .msg[data-id=${id}] .shot.orig canvas`;
  const box = (id) => `#rows .msg[data-id=${id}] .shot.orig`;
  const put = (page, id, make) => page.evaluate(([k, body]) => { const blocks = new Function('id', 'o', `return ${body}`)(k, demo.originals); demo.patch('s4', { ops: [{ op: 'upsert', message: { id: k, role: blocks[0].type === 'image' ? 'user' : 'assistant', state: 'done', blocks } }] }); }, [id, make]);
  const scrollTo = (page, top) => page.evaluate((y) => { document.querySelector('#scroll').dispatchEvent(new WheelEvent('wheel', { deltaY: -1 })); document.querySelector('#scroll').scrollTop = y; }, top);

  test('原图 1：滚进可视区自动取，最多同时两张、留十二张，移开释放，回来换新地址', async ({ page, shot }) => {
    await open(page);
    await page.evaluate(() => { demo.flags.originals = { delay: 250 }; demo.originals.fill('s4', 40); });
    await page.locator(thumb('pic-39')).waitFor();
    await page.waitForFunction(() => { const v = document.querySelector('#scroll').getBoundingClientRect(); return [...document.querySelectorAll('.shot.orig')].filter((b) => { const r = b.getBoundingClientRect(); return r.bottom > v.top + 2 && r.top < v.bottom - 2; }).every((b) => b.querySelector('canvas')); });
    const first = await asked(page, 'image');
    assert.ok(first.length < 10, `只取看得见的，实际 ${first.length}`);
    assert.ok(Math.max(...first.map((x) => x[1])) <= 2, '同时最多两张');
    await shot('H1 历史图片自动显示');
    // 一路快速滚过去，路过的不取。
    const before = first.length;
    await page.evaluate(async () => { const s = document.querySelector('#scroll'); s.dispatchEvent(new WheelEvent('wheel', { deltaY: -1 })); while (s.scrollTop > 0) { s.scrollTop -= 700; await new Promise(requestAnimationFrame); } });
    await page.locator(thumb('pic-0')).waitFor();
    assert.ok((await asked(page, 'image')).length - before < 12, '路过的没有取');
    assert.equal(await page.locator(thumb('pic-39')).count(), 0);
    // 慢慢看下来，页面里始终不超过十二张。
    let most = 0;
    for (let y = 0; y < 3000; y += 450) { await scrollTo(page, y); await page.waitForTimeout(420); most = Math.max(most, await page.locator('.shot.orig canvas').count()); }
    assert.ok(most > 3 && most <= 12, `留着 ${most} 张`);
    // 回到最下面：释放过的重新取，地址是新的。
    const count = async (id) => (await asked(page, 'image')).filter(([m]) => m === id).length;
    const was = await count('pic-39');
    await page.click('#toEnd');
    await page.locator(thumb('pic-39')).waitFor();
    assert.equal(await count('pic-39'), was + 1);
  });

  test('原图 2：取图不推动内容；大图、大小未知的点了再取；失败不打扰', async ({ page, shot }) => {
    await open(page);
    await put(page, 'big', "[o.image('s4', id, { bytes: 8 * 1048576, width: 3000, height: 1200 }), { id: 'p', type: 'plain', text: '看大图' }]");
    await put(page, 'odd', "[o.image('s4', id, { known: false }), { id: 'p', type: 'plain', text: '不知道多大' }]");
    await page.locator(box('odd')).waitFor();
    const high = () => page.evaluate(() => [...document.querySelectorAll('#rows .msg')].map((m) => m.getBoundingClientRect().height));
    await page.waitForTimeout(500);
    assert.equal((await asked(page, 'image')).length, 0, '没有自动取');
    assert.equal((await page.innerText(box('big'))).trim(), '8.0 MB');
    assert.equal((await page.innerText(box('odd'))).trim(), '截图.png');
    await shot('H2 大图先占位');
    const heights = await high();
    await page.click(box('big'));
    await page.waitForFunction(() => document.querySelector('#zoom .in > img')?.naturalWidth === 3000);
    await shot('H3 看原图');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('#zoom').open && !document.querySelector('#zoom').childElementCount);
    assert.equal(await page.locator(thumb('big')).count(), 1, '看过以后留下小图');
    assert.deepEqual(await high(), heights, '行高不变');
    assert.equal(await page.evaluate(() => document.activeElement.dataset.do), 'original', '焦点回到原处');
    // 再看一次要换新地址。
    await page.click(box('big'));
    await page.waitForFunction(() => document.querySelector('#zoom .in > img')?.naturalWidth === 3000);
    assert.equal((await asked(page, 'image')).length, 2);
    await page.click('#zoom [data-do=zoom-close]');
    // 自动取失败：占位还在，没有提示，也不反复取。
    await page.evaluate(() => { demo.flags.originals = { fail: 'unavailable' }; });
    await put(page, 'bad', "[o.image('s4', id), { id: 'p', type: 'plain', text: '取不到' }]");
    await page.waitForFunction(() => demo.log.filter(([k]) => k === 'image').length === 3);
    await page.waitForTimeout(400);
    assert.equal((await asked(page, 'image')).length, 3);
    assert.equal(await page.locator('[role=alert]').count(), 0);
    // 主动点开失败要说清，能重试。
    await page.click(box('bad'));
    await page.locator('#zoom [role=alert]', { hasText: '没取到这张图' }).waitFor();
    await shot('H4 没取到原图');
    await page.evaluate(() => { demo.flags.originals = null; });
    await page.click('#zoom [data-again]');
    await page.waitForFunction(() => document.querySelector('#zoom .in > img')?.naturalWidth === 1600);
    await page.keyboard.press('Escape');
    // 取的过程中关掉：晚到的图不会再弹出来。
    await page.evaluate(() => { demo.flags.originals = { delay: 1500 }; }); // 留足时间，机器慢时也看得到“正在取”
    await page.click(box('odd'));
    await page.getByText('正在取原图').waitFor();
    await page.keyboard.press('Escape');
    await page.waitForTimeout(1700);
    assert.equal(await page.evaluate(() => document.querySelector('#zoom').childElementCount), 0);
  });

  test('原图 3：重新读过会话后引用换新，旧的小图不闪；本地缩略图不受影响', async ({ page }) => {
    await open(page);
    await put(page, 'one', "[o.image('s4', id), { id: 'p', type: 'plain', text: '一张图' }]");
    await page.locator(thumb('one')).waitFor();
    await page.evaluate(() => {
      window.gone = 0;
      new MutationObserver(() => { if (!document.querySelector('.msg[data-id=one] .shot.orig canvas')) window.gone++; }).observe(document.querySelector('#rows'), { subtree: true, childList: true });
      demo.records.get('s4').seq += 5; // 漏了几条，页面会重新读
      demo.patch('s4', { state: 'idle' });
      demo.originals.renew('s4');
    });
    await page.waitForFunction(() => demo.log.filter(([k]) => k === 'image').length === 2);
    await page.waitForTimeout(300);
    assert.equal(await page.evaluate(() => gone), 0, '没有闪');
    await page.click(box('one'));
    await page.waitForFunction(() => document.querySelector('#zoom .in > img')?.naturalWidth === 1600);
  });

  test('原图 5：工具结果里的图片，展开才取，收起释放，多的说明张数', async ({ page, shot }) => {
    await open(page);
    await put(page, 'look', "[{ id: 't', type: 'tools', calls: [o.shots('s4', id, 2), o.shots('s4', id, 8, 5), o.call('s4', id, 'x'.repeat(900))] }]");
    const msg = page.locator('.msg[data-id=look]');
    await msg.locator('summary').first().waitFor();
    const calls = msg.locator('.call');
    await page.waitForTimeout(400);
    assert.equal((await asked(page, 'image')).length, 0, '收起时不取');
    await msg.locator('.tools > summary').click();
    assert.match(await calls.nth(0).locator('summary').innerText(), /2 张图/);
    assert.match(await calls.nth(1).locator('summary').innerText(), /13 张图/);
    await page.waitForTimeout(400);
    assert.equal((await asked(page, 'image')).length, 0, '只展开外层也不取');
    await calls.nth(0).locator('summary').click();
    await page.waitForFunction(() => document.querySelectorAll('.msg[data-id=look] .call-pics canvas').length === 2);
    assert.equal(await calls.nth(0).locator('.out').isVisible(), false, '只有图就不写“没有输出”');
    // 两张各是各的，引用没有串。
    const colors = await page.evaluate(() => [...document.querySelectorAll('.msg[data-id=look] .call-pics canvas')].map((c) => [...c.getContext('2d').getImageData(4, 4, 1, 1).data].join()));
    assert.equal(new Set(colors).size, 2);
    await calls.nth(0).locator('.shot').nth(1).click();
    await page.waitForFunction(() => document.querySelector('#zoom .in > img')?.naturalWidth === 1600);
    assert.equal(await page.getAttribute('#zoom .in > img', 'alt'), '图片 2');
    await page.keyboard.press('Escape');
    // 收起就释放，再展开换新地址。
    const before = (await asked(page, 'image')).length;
    await calls.nth(0).locator('summary').click();
    await page.waitForFunction(() => !document.querySelector('.msg[data-id=look] .call-pics canvas'));
    await calls.nth(0).locator('summary').click();
    await page.waitForFunction(() => document.querySelectorAll('.msg[data-id=look] .call-pics canvas').length === 2);
    assert.equal((await asked(page, 'image')).length, before + 2);
    await calls.nth(1).locator('summary').click();
    await calls.nth(1).getByText('还有 5 张，可到终端查看').waitFor();
    await page.waitForFunction(() => document.querySelectorAll('.msg[data-id=look] .call-pics canvas').length >= 6);
    assert.ok(Math.max(...(await asked(page, 'image')).map((x) => x[1])) <= 2);
    await shot('H7 工具结果里的图片');
    // 没有图的调用不变。
    await calls.nth(2).locator('summary').click();
    await calls.nth(2).getByText('查看完整输出').waitFor();
    assert.equal(await calls.nth(2).locator('.call-pics').count(), 0);
  });

  test('原图 4：滚动时不解码不画图，主线程不被占住', async ({ page, report }) => {
    await open(page);
    await page.evaluate(() => { demo.flags.originals = { delay: 5 }; demo.originals.fill('s4', 120); });
    await page.locator(thumb('pic-119')).waitFor();
    const r = await page.evaluate(async () => {
      const s = document.querySelector('#scroll');
      const long = [];
      new PerformanceObserver((l) => l.getEntries().forEach((e) => long.push(Math.round(e.duration)))).observe({ entryTypes: ['longtask'] });
      let drawn = 0;
      const native = CanvasRenderingContext2D.prototype.drawImage;
      CanvasRenderingContext2D.prototype.drawImage = function (...a) { drawn++; return native.apply(this, a); };
      s.dispatchEvent(new WheelEvent('wheel', { deltaY: -1 }));
      const gaps = [];
      let last = performance.now();
      // 慢到每张都会停留超过 150 ms，于是边滚边取。
      for (let i = 0; i < 360; i++) { s.scrollTop -= 9; const t = await new Promise(requestAnimationFrame); if (i > 5) gaps.push(t - last); last = t; }
      const during = drawn;
      gaps.sort((a, b) => a - b);
      return { during, long, p50: gaps[gaps.length >> 1], p95: gaps[Math.floor(gaps.length * 0.95)], asked: demo.log.filter(([k]) => k === 'image').length };
    });
    report(`边滚边取 ${r.asked} 张：每帧中位 ${r.p50.toFixed(1)}、95% ${r.p95.toFixed(1)} ms，超过 50 ms 的任务 ${r.long.length} 个`);
    assert.equal(r.during, 0, '滚动时没有画图');
    assert.ok(r.p95 < 34, `95% ${r.p95}`);
    await page.waitForFunction(() => document.querySelectorAll('.shot.orig canvas').length > 2);
  }, { alone: true });

  test('完整输出 1：点了才读，按段接着读，收起就停', async ({ page, shot }) => {
    await open(page);
    // 有中文、标签和终端控制字符；约 200 KB。
    await put(page, 'run', "[{ id: 't', type: 'tools', calls: [o.call('s4', id, Array.from({ length: 5000 }, (_, i) => `第 ${i} 行：<b>入座率</b> ${i % 97}%`).join('\\n') + '\\n最后一行'), o.call('s4', id, '另一次 ' + 'x'.repeat(400))] }]");
    await page.locator('.msg[data-id=run] summary').first().click();
    await page.locator('.msg[data-id=run] .call > summary').first().click();
    const call = page.locator('.msg[data-id=run] .call').first();
    const bar = call.locator('.out-bar');
    assert.match(await bar.innerText(), /^查看完整输出（\d+ KB）$/);
    await page.waitForTimeout(300);
    assert.equal((await asked(page, 'output')).length, 0, '展开摘要不读全文');
    await shot('H5 查看完整输出');
    await bar.getByText('查看完整输出').click();
    await bar.getByText('未读完，已读 64 KB').waitFor();
    const text = () => call.locator('.out').evaluate((n) => n.textContent);
    assert.match(await text(), /^第 0 行：<b>入座率<\/b> 0%\n第 1 行/, '替换摘要，不接在后面');
    assert.equal(await call.locator('.out b').count(), 0, '按纯文本');
    await shot('H6 未读完');
    await bar.getByText('继续读').click();
    await bar.getByText('未读完，已读 128 KB').waitFor();
    // 中途失败：已读的留着，重试从断的地方接。
    await page.evaluate(() => { demo.flags.originals = { failAt: 131000 }; });
    await bar.getByText('继续读').click();
    await bar.getByText(/未读完，已读 128 KB.*没读到，请再试一次/).waitFor();
    assert.match(await text(), /^第 0 行/);
    await page.evaluate(() => { demo.flags.originals = null; });
    await bar.getByText('重试').click();
    await page.waitForFunction(() => /已读 19\d KB|已读完/.test(document.querySelector('.msg[data-id=run] .out-bar').innerText));
    if (await bar.getByText('全部读完').count()) await bar.getByText('全部读完').click();
    await bar.getByText('已读完').waitFor();
    const whole = await text();
    assert.ok(whole.endsWith('最后一行'));
    assert.deepEqual(whole.split('\n').slice(0, 5000), Array.from({ length: 5000 }, (_, i) => `第 ${i} 行：<b>入座率</b> ${i % 97}%`), '不重不漏');
    // 另一次调用互不影响。
    await page.locator('.msg[data-id=run] .call > summary').nth(1).click();
    assert.match(await page.locator('.msg[data-id=run] .out-bar').nth(1).innerText(), /^查看完整输出/);
    await bar.getByText('收起全文').click();
    assert.ok((await text()).length < 400);
    assert.match(await bar.innerText(), /^查看完整输出/);
  });

  test('完整输出 2：滚走再回来接着看；折叠就停；对不上不当成全文；没有引用不出现', async ({ page }) => {
    await open(page);
    await page.evaluate(() => { demo.flags.originals = { delay: 150 }; });
    await put(page, 'run', "[{ id: 't', type: 'tools', calls: [o.call('s4', id, 'a行\\n'.repeat(200000)), { kind: 'run', target: 'ls', state: 'done', output: 'x', truncated: true, originalBytes: 3000 }] }]");
    await page.locator('.msg[data-id=run] summary').first().click();
    for (const i of [0, 1]) await page.locator('.msg[data-id=run] .call > summary').nth(i).click();
    assert.equal(await page.locator('.msg[data-id=run] .out-bar').count(), 1);
    await page.getByText('原输出 2.9 KB，后面的输出没有显示').waitFor();
    const bar = page.locator('.msg[data-id=run] .out-bar');
    await bar.getByText('查看完整输出').click();
    await bar.getByText('全部读完').click();
    await page.waitForFunction(() => demo.log.filter(([k]) => k === 'output').length >= 4);
    // 折叠这次调用：不再往下读。
    await page.locator('.msg[data-id=run] .call > summary').first().click();
    const n = (await asked(page, 'output')).length;
    await page.waitForTimeout(600);
    assert.ok((await asked(page, 'output')).length <= n, '折叠后停下');
    // 折叠事件是稍后才派发的，等页面记下来再往下走。
    await page.evaluate(() => { window.reopened = false; document.addEventListener('toggle', (e) => { if (e.target.dataset.open === 't/0' && e.target.open) window.reopened = true; }, true); });
    await page.locator('.msg[data-id=run] .call > summary').first().click();
    await bar.getByText('未读完').waitFor();
    await page.waitForFunction(() => reopened);
    const out = page.locator('.msg[data-id=run] .out.full');
    const long = await out.evaluate((x) => x.textContent.length);
    await out.evaluate((x) => { x.scrollTop = 900; });
    await page.waitForFunction(() => document.querySelector('.msg[data-id=run] .out-bar').output.top === 900); // 滚动事件下一帧才到
    // 会话里多了很多内容，这一行被回收，再回来还在。
    await page.evaluate(() => demo.originals.fill('s4', 30));
    await page.evaluate(() => { const s = document.querySelector('#scroll'); s.scrollTop = s.scrollHeight; });
    await page.waitForFunction(() => !document.querySelector('.msg[data-id=run]'));
    await scrollTo(page, 0);
    await out.waitFor();
    assert.equal(await out.evaluate((x) => x.textContent.length), long);
    await page.waitForFunction(() => document.querySelector('.msg[data-id=run] .out.full').scrollTop === 900);
    // 会话重新核对过，旧引用不能再用。
    await page.evaluate(() => { demo.records.get('s4').binding += '!'; demo.flags.originals = null; });
    await bar.getByText('继续读').click();
    await bar.getByText('会话刚刚变过，请重新读取').waitFor();
    assert.equal(await out.evaluate((x) => x.textContent.length), long, '已读的留着');
    await bar.getByText('重新读取会话').waitFor();
  });

  test('原图与完整输出：能力关闭时不出现，沿用原来的占位', async ({ page }) => {
    await open(page);
    await put(page, 'one', "[o.image('s4', id), { id: 'p', type: 'plain', text: '一张图' }]");
    await put(page, 'run', "[{ id: 't', type: 'tools', calls: [o.call('s4', id, 'x'.repeat(900)), o.shots('s4', id, 2)] }]");
    await page.locator('.msg[data-id=one] .fname', { hasText: '截图.png（391 KB）' }).waitFor();
    await page.locator('.msg[data-id=run] summary').first().click();
    await page.locator('.msg[data-id=run] .call > summary').first().click();
    await page.getByText('可到终端查看').waitFor();
    assert.equal(await page.locator('.out-bar, .shot.orig, .call-pics').count(), 0);
    assert.equal((await asked(page, 'image')).length, 0);
  }, { without: 'messageImage,messageOutput' });
}
