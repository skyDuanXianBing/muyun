// 看改动、消息操作、设置与通知、单独窗口、任务与用量、本机网页预览。由 run.mjs 载入。
import assert from 'node:assert/strict';

export function reviewCases(test, { ready, contrast }) {
  const log = (page, kind) => page.evaluate((k) => demo.log.filter(([n]) => n === k).map((x) => x[1]), kind);
  const open = (page, id) => page.evaluate((x) => demo.open(x), id);
  const file = (page, path) => page.locator('.c-row .go', { has: page.locator(`text="${path.split('/').pop()}"`) }).first();
  const inGroup = (page, group, name) => page.locator(`.c-group[aria-label="${group}"] .c-row`, { hasText: name });
  const review = async (page) => { await page.keyboard.press('Meta+Shift+g'); await page.locator('.c-row').first().waitFor(); };
  const act = async (page, row, name) => { await row.hover(); await row.getByRole('button', { name }).click(); };
  const settings = async (page, tab) => { await page.keyboard.press('Meta+,'); await page.locator('#ask.settings').waitFor(); if (tab) await page.click(`#ask [role=tab]:has-text("${tab}")`); };
  // 照用户的样子移动鼠标。hover() 会为了露出长行的中点把代码区横向滚走。
  const point = async (page, line) => {
    const [x, y] = await line.evaluate((el) => {
      const view = el.closest('.diffs'), v = view.getBoundingClientRect(), r = el.getBoundingClientRect();
      if (r.top < v.top || r.bottom > v.bottom) view.scrollTop += r.top - v.top - v.height / 2;
      return [v.x + 200, el.getBoundingClientRect().y + r.height / 2];
    });
    await page.waitForTimeout(80);
    await page.mouse.move(x - 5, y); await page.mouse.move(x, y);
  };
  const pref = (page, key, id) => page.click(`#ask [data-key="${key}-${id}"]`);

  test('改动 1：分组列出，逐文件看，二进制、过大、改名、冲突各有说法', async ({ page, shot }) => {
    await review(page);
    assert.deepEqual(await page.locator('.c-group').evaluateAll((l) => l.map((n) => n.getAttribute('aria-label'))), ['有冲突', '没暂存', '新文件', '已暂存']);
    assert.match(await page.innerText('.c-list .c-head'), /fix\/double-booking[\s\S]*11 个文件/);
    await shot('C1 改动列表');
    await inGroup(page, '没暂存', 'services.py').locator('.go').click();
    await page.locator('.diffs').waitFor();
    assert.match(await page.locator('.diffs .tx').first().textContent(), /\+        with transaction\.atomic/);
    await shot('C2 一个文件的改动');
    for (const [group, name, want] of [['没暂存', 'logo.png', '不是文字文件'], ['没暂存', 'dump.sql', '改动太大'], ['已暂存', 'errors.md', '内容没有变']]) {
      await page.click('.c-diff [data-act=back]');
      await inGroup(page, group, name).locator('.go').click();
      await page.locator('.c-stage .p-state', { hasText: want }).waitFor();
    }
    await page.click('.c-diff [data-act=back]');
    await inGroup(page, '有冲突', 'room.html').hover();
    assert.equal(await inGroup(page, '有冲突', 'room.html').locator('.acts button').count(), 0, '冲突只能看');
    await inGroup(page, '新文件', '.txt').locator('.go').click();
    await page.locator('.diffs', { hasText: '<script>pwned=32</script>' }).waitFor();
    assert.equal(await page.evaluate(() => window.pwned), undefined);
  });

  test('改动 2：暂存和取消不用确认；还原写明文件名，未跟踪的说明是删除', async ({ page, shot }) => {
    await review(page);
    await act(page, inGroup(page, '没暂存', 'legacy.py'), '暂存 legacy.py');
    await inGroup(page, '已暂存', 'legacy.py').waitFor();
    assert.equal(await page.locator('#ask').count(), 0);
    await act(page, inGroup(page, '已暂存', 'legacy.py'), '取消暂存 legacy.py');
    await inGroup(page, '没暂存', 'legacy.py').waitFor();

    await act(page, inGroup(page, '没暂存', 'services.py'), '还原 services.py');
    let text = await page.innerText('#ask');
    assert.match(text, /还原“services\.py”/); assert.match(text, /booking\/services\.py/); assert.match(text, /找不回来/);
    assert.equal(await page.evaluate(() => document.activeElement.value), 'no', '默认停在取消');
    await shot('C3 还原确认');
    await page.keyboard.press('Enter');
    assert.deepEqual(await log(page, 'revert'), []);
    await act(page, inGroup(page, '新文件', '预约流程.md'), '删除 预约流程.md');
    text = await page.innerText('#ask');
    assert.match(text, /从没被 Git 记录过/); assert.match(text, /废纸篓/);
    await shot('C4 删除新文件确认');
    await page.click('#ask [value=yes]');
    await inGroup(page, '新文件', '预约流程.md').waitFor({ state: 'detached' });
    assert.deepEqual(await log(page, 'revert'), [{ projectId: 'seat', paths: ['docs/预约流程.md'], confirm: true }]);

    await page.click('[data-act=revert-all][data-id=unstaged]');
    assert.equal(await page.locator('#ask li').count(), 5, '批量还原列出每个文件');
    await page.click('#ask [value=no]');
    await page.evaluate(() => { demo.flags.failPath = 'data/dump.sql'; });
    await page.click('[data-act=stage-all][data-id=unstaged]');
    await page.locator('.c-list .c-note', { hasText: 'data/dump.sql' }).waitFor();
    await inGroup(page, '没暂存', 'dump.sql').waitFor();
    await page.evaluate(() => { demo.flags.changeError = 'git_locked'; });
    await act(page, inGroup(page, '没暂存', 'dump.sql'), '暂存 dump.sql');
    await page.locator('.c-list .c-note', { hasText: '另一个 Git 操作' }).waitFor();
  });

  test('改动 3：行内意见汇成一条放进输入框，不自动发，跟着行走', async ({ page, shot }) => {
    await page.fill('#input', '已经写了一半');
    await review(page);
    await inGroup(page, '没暂存', 'services.py').locator('.go').click();
    await page.locator('.diffs .d-lines').first().waitFor();
    // 行号和内容要对齐：第一行是段头，没有行号。
    assert.deepEqual(await page.evaluate(() => { const [no, tx] = document.querySelector('.diffs .d-lines').children; const n = no.textContent.split('\n'); return [...tx.children].slice(0, 2).map((x, i) => [n[i].trim(), x.className]); }), [['', 'h'], ['28 28', 'c']]);
    const line = page.locator('.diffs .tx .p', { hasText: 'except IntegrityError' });
    await point(page, line);
    await page.click('.d-add.on');
    await page.keyboard.type('这里要记一条日志');
    await shot('C5 写意见');
    await page.keyboard.press('Meta+Enter');
    await page.locator('.d-note p', { hasText: '记一条日志' }).waitFor();
    // 键盘：↓ 走行，回车写。
    await page.keyboard.press('ArrowDown'); await page.keyboard.press('Enter');
    await page.keyboard.type('第二条'); await page.click('[data-note=save]');
    await page.keyboard.press('Enter'); await page.keyboard.type('放弃的'); await page.keyboard.press('Escape');
    assert.equal(await page.locator('.d-note').count(), 2);
    assert.match(await page.innerText('.c-foot'), /2 条意见/);
    // 文件又变了，前面多出两行，意见还在原来那行。
    await page.evaluate(() => demo.touch('seat', 'booking/services.py', 'unstaged', (d) => d.replace('@@ -28,14 +28,16 @@', '@@ -28,14 +30,16 @@')));
    await page.waitForFunction(() => document.querySelector('.diffs .no').textContent.includes('39'));
    assert.equal(await page.locator('.d-note').count(), 2);
    await page.locator('.d-note [data-note=remove]').last().click({ force: true });
    assert.equal(await page.evaluate(() => document.querySelector('.diffs').scrollLeft), 0);
    await shot('C6 意见');
    await page.click('[data-act=compose]');
    const text = await page.inputValue('#input');
    assert.match(text, /^已经写了一半\n\n看了“图书馆预约”里还没提交的改动/);
    assert.match(text, /1\. booking\/services\.py 第 39 行\n   > except IntegrityError as err:\n   这里要记一条日志/);
    assert.doesNotMatch(text, /第二条|放弃的/);
    assert.equal(await page.locator('.d-note').count(), 0);
    assert.deepEqual(await log(page, 'send'), []);
  });

  test('改动 4：不是 Git、没有改动、读不到、读的时候又变了', async ({ page, shot }) => {
    const see = async (id, want) => { await page.evaluate((x) => demo.emit('app.command', { command: 'new', id: x }), id); await page.keyboard.press('Meta+Shift+g'); await page.locator('.p-page:not([hidden]) .c-files .p-state', { hasText: want }).waitFor(); };
    await see('sand', '没有用 Git');
    await see('recipe', '没有未提交的改动');
    await page.evaluate(() => { demo.flags.failChanges = true; });
    await see('tide', '没能读取改动');
    await page.click('.p-page:not([hidden]) .c-files [data-act=reload]');
    await page.locator('.p-page:not([hidden]) .c-files .p-state', { hasText: '没有未提交的改动' }).waitFor();
    await open(page, 's1');
    await review(page);
    await page.evaluate(() => { demo.flags.moving = 1; });
    await inGroup(page, '没暂存', 'services.py').locator('.go').click();
    await page.locator('.diffs', { hasText: 'IntegrityError' }).waitFor();
    await page.click('.c-diff [data-act=back]');
    await page.evaluate(() => { demo.flags.moving = 9; });
    await inGroup(page, '没暂存', 'legacy.py').locator('.go').click();
    await page.locator('.c-stage .p-state', { hasText: '一直在变' }).waitFor();
    await shot('C7 一直在变');
    await page.evaluate(() => { demo.flags.moving = 0; });
    await page.click('.c-stage [data-act=again]');
    await page.locator('.diffs', { hasText: '旧的写法' }).waitFor();
    // 正在写意见时内容变了，不把写了一半的字换掉。
    await point(page, page.locator('.diffs .tx .m').first());
    await page.click('.d-add.on'); await page.keyboard.type('写到一半');
    await page.evaluate(() => demo.touch('seat', 'booking/legacy.py'));
    await page.locator('.c-diff .c-note', { hasText: '又变了' }).waitFor();
    assert.equal(await page.inputValue('.d-note textarea'), '写到一半');
  });

  test('改动 5：关掉就不再盯着仓库，窄面板一次看一个，宽面板并排', async ({ page, shot }) => {
    await review(page);
    assert.equal((await log(page, 'watch')).at(-1), 'seat');
    await page.click('[data-do=p-close]');
    assert.equal((await log(page, 'watch')).at(-1), null);
    await review(page);
    assert.equal((await log(page, 'watch')).at(-1), 'seat');
    await page.click('#pMax');
    await inGroup(page, '没暂存', 'services.py').locator('.go').click();
    await page.locator('.diffs').waitFor();
    assert.ok(await page.locator('.c-list').isVisible() && await page.locator('.c-diff').isVisible());
    await shot('C8 放大后并排');
    await page.keyboard.press('Escape');
    await page.setViewportSize({ width: 700, height: 800 });
    await page.keyboard.press('Meta+Shift+g');
    await page.locator('.diffs').waitFor(); // 窄了以后只剩一列，还停在刚才看的文件
    assert.equal(await page.evaluate(() => { const r = document.querySelector('#panel').getBoundingClientRect(); return r.right <= innerWidth + 1 && document.documentElement.scrollWidth <= innerWidth; }), true);
    await shot('C9 窄窗口');
  });

  test('改动 6：1 万行差异，打开和滚动不卡', async ({ page, report }) => {
    await review(page);
    const cost = await page.evaluate(async () => {
      const frame = () => new Promise((r) => requestAnimationFrame(r));
      const t = performance.now();
      [...document.querySelectorAll('.c-row .go')].find((n) => n.textContent.includes('seats.json')).click();
      while (!document.querySelector('.diffs')) await frame();
      await frame();
      const opened = performance.now() - t;
      const view = document.querySelector('.diffs');
      const gaps = [];
      let last = performance.now();
      for (let i = 0; i < 120; i++) { view.scrollTop += 900; await frame(); const n = performance.now(); gaps.push(n - last); last = n; }
      gaps.sort((a, b) => a - b);
      const spans = [...view.querySelectorAll('.tx > span')];
      const rows = spans.reduce((n, el) => n + el.textContent.split('\n').length, 0);
      const run = spans.find((n) => n.textContent.includes('A500-5'));
      const range = document.createRange();
      range.selectNodeContents(run);
      const selection = getSelection();
      selection.removeAllRanges(); selection.addRange(range);
      // Chromium 触发自己的复制事件，在捕获阶段核对默认纯文本选区。
      // 取消默认动作，不写入系统剪贴板。
      let copied = null;
      const capture = (event) => {
        event.preventDefault();
        event.stopImmediatePropagation();
        copied = { text: selection.toString(), trusted: event.isTrusted };
      };
      document.addEventListener('copy', capture, true);
      try { document.execCommand('copy'); }
      finally { document.removeEventListener('copy', capture, true); }
      selection.removeAllRanges();
      const searchable = window.find('A500-5');
      selection.removeAllRanges();
      return { opened, mid: gaps[60], slow: gaps[114], rows, nodes: spans.length, end: view.scrollTop, searchable, copied };
    });
    report(`${cost.rows} 行，打开 ${cost.opened.toFixed(0)} ms，滚动每帧中位 ${cost.mid.toFixed(1)} ms、95% ${cost.slow.toFixed(1)} ms`);
    assert.ok(cost.rows >= 10000 && cost.end > 50000);
    assert.ok(cost.nodes < cost.rows && cost.searchable);
    assert.equal(cost.copied?.trusted, true);
    assert.deepEqual(cost.copied.text.split('\n').map((s) => s.match(/A500-\d+/)?.[0]), Array.from({ length: 12 }, (_, i) => `A500-${i}`));
    assert.match(cost.copied.text, /A500-4[^\n]*\n [^\n]*A500-5/);
    // 键盘进入同色段的中间一行，插入和取消意见后仍然指向这一行。
    await page.locator('.diffs').focus();
    await page.evaluate(() => { document.querySelector('.diffs').scrollTop = 0; });
    await page.waitForFunction(() => {
      const view = document.querySelector('.diffs');
      return view.scrollTop === 0 && view.querySelector('.d-lines').getBoundingClientRect().height > 0;
    });
    for (let i = 0; i < 6; i++) await page.keyboard.press('ArrowDown');
    assert.match(await page.locator('.diffs .here').textContent(), /A0-5/);
    await page.keyboard.press('Enter'); await page.locator('.d-note.write textarea').waitFor();
    await page.keyboard.press('Escape');
    assert.match(await page.locator('.diffs .here').textContent(), /A0-5/);
    await page.locator('.diffs .here').waitFor({state:'visible'});
    assert.ok(cost.opened < 1000 && cost.slow < 34);
  }, { alone: true });

  test('改动 8：写意见、保存、换文件都不动横向位置，意见框不撑宽代码区', async ({ page }) => {
    await review(page);
    await inGroup(page, '没暂存', 'services.py').locator('.go').click();
    await page.locator('.diffs .d-lines').first().waitFor();
    const look = () => page.evaluate(async () => {
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); // 意见框的宽度在画出来之前才补上，不能抢在同一帧里量
      const view = document.querySelector('.diffs'), v = view.getBoundingClientRect();
      const cards = [...view.querySelectorAll('.d-note')].map((n) => n.getBoundingClientRect());
      return { left: view.scrollLeft, wide: view.scrollWidth, fits: cards.every((r) => r.left >= v.left && r.right <= v.left + view.clientWidth), cards: cards.length };
    });
    const { wide } = await look();
    const same = async (left, cards, step) => assert.deepEqual(await look(), { left, wide, fits: true, cards }, step);
    const line = page.locator('.diffs .tx .p', { hasText: 'except IntegrityError' });
    for (const left of [0, 60]) {
      await page.evaluate((x) => { document.querySelector('.diffs').scrollLeft = x; }, left);
      await point(page, line);
      await page.click('.d-add.on'); await same(left, 1, '打开意见框');
      await page.keyboard.type('很长的意见'.repeat(40)); await same(left, 1, '输入');
      await page.keyboard.press('Meta+Enter'); await same(left, 1, '保存');
      await page.keyboard.press('ArrowDown'); await page.keyboard.press('Enter'); await same(left, 2, '键盘写');
      await page.keyboard.press('Escape'); await same(left, 1, '取消');
      await page.click('.c-diff [data-act=step][data-id="1"]');
      await page.locator('.diffs:not([aria-label^="services.py"]) .d-lines').first().waitFor(); // 标题先换，内容读到才换
      assert.equal((await look()).left, 0, '没看过的文件从最左开始');
      await page.click('.c-diff [data-act=step][data-id="-1"]');
      await line.waitFor(); await same(left, 1, '回到原来的文件');
      if (!left) { await page.click('.d-note [data-note=remove]'); await same(0, 0, '删掉'); }
    }
    // 那一行没了，意见移到最上面，横向滚过去也看得全。
    await page.evaluate(() => demo.touch('seat', 'booking/services.py', 'unstaged', (d) => d.replace('except IntegrityError as err', 'except Exception as err')));
    await page.locator('.d-lost .d-note').waitFor();
    await same(60, 1, '内容变了');
  });

  test('改动 7：所选文件夹以外的改动只提示数量', async ({ page, shot }) => {
    await page.evaluate(() => { demo.flags.outside = 4; });
    await review(page);
    await page.locator('.c-list .c-note', { hasText: '以外还有 4 个改动' }).waitFor();
    await shot('C9b 仓库里其他位置的改动');
    await page.evaluate(() => { demo.flags.outside = 0; });
    await page.click('.c-list [data-act=reload]');
    await page.waitForFunction(() => !document.querySelector('.c-list .c-note').textContent);
  });

  test('消息 1：复制、重新生成、分叉；来源不支持的不出现', async ({ page, shot }) => {
    const last = page.locator('#rows .msg').last();
    await open(page, 's3'); await ready(page, '座位图');
    await last.locator('.m-acts.stay').waitFor();
    assert.deepEqual(await last.locator('.m-acts button').evaluateAll((l) => l.map((b) => b.title)), ['复制', '重新生成', '从这里分出新会话']);
    assert.deepEqual(await page.locator('#rows .msg.user .m-acts').first().locator('button').evaluateAll((l) => l.map((b) => b.title)), ['复制', '修改后重发', '从这里分出新会话']);
    await page.locator('#rows .msg.user').first().hover();
    await shot('C10 消息操作');
    await last.locator('[data-id=copy]').click();
    assert.ok((await log(page, 'copy')).at(-1).length > 10);
    await last.locator('[data-id=regenerate]').click();
    assert.match(await page.innerText('#ask'), /已经改过的文件不会还原/);
    await page.click('#ask [value=yes]');
    await ready(page, '好的，我按这个思路改');
    assert.equal((await log(page, 'regenerate'))[0].confirm, true);
    await open(page, 's4'); await ready(page, '入座率');
    await last.locator('.m-acts.stay').waitFor();
    assert.deepEqual(await last.locator('.m-acts button').evaluateAll((l) => l.map((b) => b.title)), ['复制', '从这里分出新会话']);
    await last.locator('[data-id=fork]').click();
    await page.locator('#bar h1', { hasText: '（分支）' }).waitFor();
    await open(page, 's1'); await ready(page, '座位');
    await page.locator('.ask.live').waitFor();
    assert.equal(await last.locator('.m-acts').count(), 0, '还在进行的回复没有操作');
  });

  test('消息 2：修改后重发先确认，不动正在写的草稿，失败时改好的文字还在', async ({ page, shot }) => {
    await open(page, 's3'); await ready(page, '座位图');
    await page.fill('#input', '另一份草稿');
    const user = page.locator('#rows .msg.user').first();
    const edit = async () => { await user.hover(); await user.locator('[data-id=edit]').click(); };
    await edit();
    const old = await page.inputValue('#input');
    assert.notEqual(old, '另一份草稿');
    await shot('C11 修改以前的消息');
    await page.click('[data-do=edit-cancel]');
    assert.equal(await page.inputValue('#input'), '另一份草稿');
    await edit();
    await page.fill('#input', '改过的话');
    await page.keyboard.press('Enter');
    assert.match(await page.innerText('#ask'), /会从这次对话里去掉/);
    await page.click('#ask [value=no]');
    await page.waitForFunction(() => document.querySelector('#input').value === '改过的话');
    await page.evaluate(() => { demo.flags.actError = 'terminal_draft'; });
    await page.keyboard.press('Enter'); await page.click('#ask [value=yes]');
    await page.locator('#dockNote', { hasText: '终端里还有没发的内容' }).waitFor();
    await page.waitForFunction(() => document.querySelector('#input').value === '改过的话');
    await page.keyboard.press('Enter'); await page.click('#ask [value=yes]');
    await ready(page, '改过的话');
    await page.waitForFunction(() => document.querySelector('#input').value === '另一份草稿');
    assert.equal(await page.locator('#editing .editing-note').count(), 0);
    assert.ok(!(await page.innerText('#rows')).includes(old));
    assert.deepEqual((await log(page, 'edit')).map((x) => x.confirm), [true, true]);
    assert.deepEqual(await log(page, 'send'), []);
  });

  test('设置 1：外观、字号、发送键、忙时默认、详略都马上生效并记住', async ({ page, shot }) => {
    await open(page, 'g1'); await ready(page, '文档写好了');
    const body = () => page.evaluate(() => parseFloat(getComputedStyle(document.querySelector('#log')).fontSize));
    await settings(page);
    await shot('C12 设置 常规');
    await pref(page, 'textSize', 'large');
    assert.equal(await body(), 17);
    await pref(page, 'toolDetail', 'full'); await pref(page, 'theme', 'dark'); await pref(page, 'busyDelivery', 'steer');
    await shot('C13 设置 深色');
    await pref(page, 'sendKey', 'mod');
    await page.keyboard.press('Escape');
    assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), 'dark');
    assert.ok(await page.locator('#log .tools[open]').count() > 0, '详细时直接展开');
    await page.locator('#log .tools[open] > summary').first().click();
    const shut = await page.locator('#log .tools:not([open])').count();
    assert.ok(shut > 0);
    await page.fill('#input', '第一行'); await page.keyboard.press('Enter'); await page.keyboard.type('第二行');
    assert.equal(await page.inputValue('#input'), '第一行\n第二行', '回车只换行');
    await page.evaluate(() => document.querySelector('#input').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, isComposing: true, bubbles: true, cancelable: true })));
    assert.equal(await page.inputValue('#input'), '第一行\n第二行', '组字时不发送');
    await page.keyboard.press('Meta+Enter');
    await ready(page, '第二行');
    await page.keyboard.press('Meta+/');
    assert.match(await page.innerText('#ask'), /发送\s*⌘↩/);
    await page.keyboard.press('Escape');
    await settings(page); await pref(page, 'toolDetail', 'brief'); await page.keyboard.press('Escape');
    assert.match(await page.locator('#log .tools summary').first().innerText(), /^\d+ 步/);
  });

  test('设置 2：默认模型只写进新建的会话；通知先请求许可；归档可取回', async ({ page, shot }) => {
    await settings(page, '新会话');
    await page.locator('#ask select').first().waitFor();
    assert.match(await page.innerText('#setPage'), /不会改 agent 自己的设置/);
    await page.selectOption('#ask [data-key=d-pi-model]', 'a/Opus 5.6');
    await page.selectOption('#ask [data-key=d-pi-effort]', 'high');
    await shot('C14 设置 新会话');
    await page.click('#ask [role=tab]:has-text("通知")');
    await page.locator('#ask .switch').first().waitFor();
    assert.deepEqual(await page.locator('#ask .switch').evaluateAll((l) => l.map((n) => n.getAttribute('aria-checked'))), ['false', 'false', 'false', 'false']);
    await page.evaluate(() => { demo.flags.denyNotify = true; });
    await page.click('#ask [data-key=n-done]');
    await page.locator('#ask [data-set=notify-system]').waitFor();
    await shot('C15 设置 通知');
    assert.deepEqual(await log(page, 'notify'), [{ done: true }]);
    await page.evaluate(() => { for (const id of ['s5', 's6']) demo.records.get(id).session.archived = true; });
    await page.click('#ask [role=tab]:has-text("已归档")');
    await page.locator('#ask .set-list li').nth(1).waitFor();
    await shot('C16 设置 已归档');
    await page.click('#ask [data-set=put-back] >> nth=0');
    await page.waitForFunction(() => document.querySelectorAll('#ask .set-list li').length === 1);
    await page.click('#ask .set-list .go');
    await page.locator('#ask').waitFor({ state: 'detached' });
    await page.click('#newBtn'); await page.click('[data-key=ag-pi]');
    await page.locator('#ctlRight', { hasText: 'Opus 5.6' }).waitFor();
    await page.fill('#input', '新建一个'); await page.click('#send');
    await page.waitForFunction(() => demo.log.some(([k]) => k === 'create'));
    assert.deepEqual(JSON.parse(JSON.stringify((await log(page, 'create'))[0])), { model: 'a/Opus 5.6', effort: 'high' });
    assert.deepEqual(await log(page, 'set'), [], '没有改动任何现有会话');
  });

  test('任务与用量：来源给了才显示，子任务能打开', async ({ page, shot }) => {
    await open(page, 'g1'); await ready(page, '预约流程');
    assert.equal(await page.locator('.tasks').count(), 0);
    await page.evaluate(() => { demo.tasks('g1'); demo.quota('g1'); });
    await page.click('.tasks-head');
    assert.match(await page.innerText('.tasks'), /2 项任务正在运行，1 项失败[\s\S]*监听 localhost:8000/);
    await page.click('[data-do=usage]');
    assert.match(await page.innerText('#pop'), /本周额度[\s\S]*已用 62%[\s\S]*\$1\.20/);
    await shot('C17 任务与用量');
    await page.keyboard.press('Escape');
    await page.click('.tasks [data-do=open]');
    await page.locator('#bar h1', { hasText: '导出每周入座率' }).waitFor();
  });

  test('网页预览：只开本机地址，菜单盖上时让开，连不上和被拦都有说明', async ({ page, shot }) => {
    const fake = page.locator('.mock-web');
    const go = async (text) => { await page.fill('.w-bar input', text); await page.keyboard.press('Enter'); };
    await page.keyboard.press('Meta+Shift+l');
    await page.locator('.w-stage .p-state').waitFor();
    for (const bad of ['https://example.com', 'http://localhost.example.com:3000', 'http://localhost@example.com', 'javascript:alert(1)', 'file:///etc/hosts', 'http://user:pw@localhost:3000']) { await go(bad); await page.locator('.w-note [role=alert]').waitFor(); }
    assert.deepEqual(await log(page, 'web'), [], '不合规的地址不交给宿主');
    await go('3000');
    await fake.waitFor();
    assert.deepEqual(await log(page, 'web'), ['http://localhost:3000/']);
    await page.locator('#pTabs .on', { hasText: '预约系统' }).waitFor();
    const same = await page.evaluate(() => { const a = document.querySelector('.mock-web').getBoundingClientRect(), b = document.querySelector('.w-stage').getBoundingClientRect(); return Math.abs(a.x - b.x) + Math.abs(a.width - b.width) + Math.abs(a.height - b.height); });
    assert.ok(same < 1);
    await shot('C18 网页预览');
    await page.click('#pAdd'); assert.ok(await fake.isHidden(), '菜单盖上时让开'); await page.keyboard.press('Escape'); await fake.waitFor();
    await settings(page); assert.ok(await fake.isHidden()); await page.keyboard.press('Escape'); await fake.waitFor();
    await go('http://127.0.0.1:8000/a'); await page.locator('.w-bar [data-act=back]:enabled').waitFor();
    await page.click('.w-bar [data-act=back]');
    await page.waitForFunction(() => document.querySelector('.w-bar input').value === 'http://localhost:3000/');
    await page.evaluate(() => demo.webAway());
    await page.locator('.w-note', { hasText: 'example.com' }).waitFor();
    await page.evaluate(() => demo.webDone());
    await page.waitForTimeout(100);
    assert.match(await page.innerText('.w-note'), /example\.com/, '同一页加载完，提示还在');
    await page.click('.w-note [data-act=browser]');
    assert.deepEqual((await log(page, 'openUrl')).at(-1), 'https://example.com/login');
    await go('localhost:9999');
    await page.locator('.w-stage .p-state', { hasText: '连不上 localhost:9999' }).waitFor();
    assert.ok(await fake.isHidden());
    await shot('C19 连不上');
    await page.click('#pTabs .on .shut');
    assert.equal((await log(page, 'webClose')).length, 1);
    assert.equal(await fake.count(), 0);
  });

  test('能力关闭：没有任何 C 批入口', async ({ page }) => {
    await page.addInitScript(() => { window.demoCapabilities = Object.fromEntries(['changes', 'changesStage', 'changesRevert', 'notifications', 'badge', 'archivedAll', 'sessionHide', 'sessionWindow', 'windowPin', 'webPreview', 'newControls'].map((k) => [k, false])); });
    await page.reload(); await page.locator('#rows .msg').first().waitFor();
    assert.equal(await page.locator('#bar [data-do=changes], #bar [data-do=pin]').count(), 0);
    await page.click('#panelToggle'); await page.locator('.d-row').first().waitFor();
    assert.ok(await page.locator('#pAdd').isHidden());
    await page.keyboard.press('Meta+Shift+g'); await page.keyboard.press('Meta+Shift+l');
    assert.equal(await page.locator('.c-box, .w-box').count(), 0);
    await page.keyboard.press('Meta+Shift+p');
    assert.doesNotMatch(await page.innerText('#pop'), /没提交的改动|本机网页|单独窗口|最前/);
    await page.keyboard.press('Escape');
    await settings(page);
    assert.deepEqual(await page.locator('#ask [role=tab]').allInnerTexts(), ['常规']);
  });

  test('单独窗口：没有左栏，只看一个会话，能置顶', async ({ page, shot }) => {
    await page.click('[data-key=s-s3]', { button: 'right' });
    await page.click('#pop .row:has-text("在单独窗口打开")');
    assert.deepEqual(await log(page, 'window'), ['s3']);
    await page.addInitScript(() => { window.demoWindow = { kind: 'session', sessionId: 's3' }; });
    await page.setViewportSize({ width: 720, height: 800 });
    await page.reload(); await ready(page, '座位图');
    assert.ok(await page.locator('#side').isHidden() && await page.locator('#sideToggle').isHidden());
    await page.keyboard.press('Meta+n');
    assert.equal(await page.locator('.start').count(), 0);
    await page.click('#bar [data-do=pin]');
    await page.locator('#bar [data-do=pin][aria-pressed=true]').waitFor();
    await shot('C20 单独窗口');
    assert.equal(await page.title(), await page.innerText('#bar h1'));
  });

  test('回到窗口就清掉未读；别的窗口改了设置会跟上', async ({ page }) => {
    await page.evaluate(() => { const r = demo.records.get(demo.shown); r.session.unread = true; demo.patch(r.session.id, {}); });
    await page.waitForTimeout(50);
    await page.evaluate(() => dispatchEvent(new Event('focus')));
    await page.waitForFunction(() => demo.log.some(([k, v]) => k === 'mark' && v.unread === false));
    await page.evaluate(() => demo.emit('prefs.changed', { patch: { theme: 'dark', textSize: 'small' } }));
    assert.deepEqual(await page.evaluate(() => [document.documentElement.dataset.theme, document.documentElement.dataset.size]), ['dark', 'small']);
  });

  for (const theme of ['light', 'dark']) test(`C 批外观 ${theme}：对比度 4.5，字号最大也不溢出`, async ({ page, shot, report }) => {
    let lowest = 99;
    const look = async (name, root) => { const c = await page.evaluate(contrast, root); assert.deepEqual(c.bad, [], name); lowest = Math.min(lowest, c.lowest); };
    await open(page, 'g1'); await ready(page, '预约流程');
    await page.evaluate(() => demo.tasks('g1')); await page.click('.tasks-head');
    await review(page); await look('列表');
    await page.click('#pMax'); await inGroup(page, '没暂存', 'services.py').locator('.go').click(); await page.locator('.diffs').waitFor(); await look('差异');
    if (theme === 'dark') await shot('C21 深色 并排');
    await page.click('#pMax');
    for (const tab of ['常规', '新会话', '通知', '已归档', '已移除']) { await settings(page, tab); await page.waitForTimeout(250); await look(tab, '#ask'); await page.keyboard.press('Escape'); }
    await settings(page); await pref(page, 'textSize', 'huge'); await page.setViewportSize({ width: 900, height: 700 });
    await shot(`C22 ${theme} 特大字号`);
    assert.equal(await page.evaluate(() => { const b = document.querySelector('#ask'); return b.scrollWidth <= b.clientWidth && document.documentElement.scrollWidth <= innerWidth; }), true);
    report(`最低对比度 ${lowest.toFixed(2)}`);
  }, { theme });
}
