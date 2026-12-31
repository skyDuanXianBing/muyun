// 左栏菜单、改名、标记、拖动，以及命令面板、快捷键、查找和前进后退。由 run.mjs 载入。
import assert from 'node:assert/strict';

export function sideCases(test, { ready }) {
  const log = (page, kind) => page.evaluate((k) => demo.log.filter(([n]) => n === k).map((x) => x[1]), kind);
  const order = (page, tag) => page.evaluate((t) => [...document.querySelectorAll(`#tree .proj[data-tag="${t}"]`)].map((n) => n.dataset.id), tag);
  const right = (page, selector) => page.click(selector, { button: 'right' });
  const pick = (page, text) => page.locator('#pop .row, #sub .row', { hasText: text }).first().click();
  const focused = (page) => page.evaluate(() => document.activeElement.dataset.key || document.activeElement.id);

  test('左栏菜单：右键和“更多”是同一份，分组、项目、历史、运行中都有', async ({ page, shot }) => {
    for (const [row, key, want] of [
      ['[data-key=t-work]', 'ot-work', ['添加文件夹', '重命名', '换颜色', '下移', '收起里面的项目', '收起全部分组', '删除分组']],
      ['[data-key=p-seat]', 'o-seat', ['在这里新建会话', 'VS Code', '访达', '新建终端标签页', '工作树', '下移', '从左栏移走']],
      ['#tree [data-key=s-s1]', 'os-s1', ['打开终端', '重命名', '置顶', '标为未读', '归档', '复制会话编号', '结束会话']],
      ['#agents [data-key=a-s1]', 'oa-s1', ['打开终端', '重命名', '置顶', '结束会话']],
    ]) {
      await right(page, row);
      const text = await page.innerText('#pop');
      for (const w of want) assert.ok(text.includes(w), `${row} 缺 ${w}`);
      await shot(`B1 右键 ${key}`);
      await page.keyboard.press('Escape');
      assert.equal(await focused(page), key);
      // 运行中的行，鼠标移上来只有 ×；“更多”用键盘。
      if (key.startsWith('oa-')) await page.keyboard.press('Enter'); else { await page.hover(row); await page.click(`[data-key=${key}]`); }
      assert.equal(await page.innerText('#pop'), text, '两种打开方式内容相同');
      await page.keyboard.press('Escape');
    }
    assert.equal(await page.getAttribute('[data-key=p-seat]', 'aria-expanded'), 'true', '菜单不影响展开状态');
    await right(page, '[data-key=s-s3]');
    assert.doesNotMatch(await page.innerText('#pop'), /结束会话|打开终端/, '没在运行的不能结束');
  });

  test('左栏键盘：↑↓ 走行，→ 到更多，回车打开菜单', async ({ page }) => {
    await page.focus('[data-key=p-seat]');
    await page.keyboard.press('ArrowDown');
    assert.equal(await focused(page), 's-s1');
    await page.keyboard.press('ArrowRight');
    assert.equal(await focused(page), 'os-s1');
    await page.keyboard.press('Enter');
    await page.locator('#pop').waitFor();
    await page.keyboard.press('Escape');
    await page.keyboard.press('ArrowLeft');
    assert.equal(await focused(page), 's-s1');
  });

  test('改名：就地编辑，组字回车不保存，Esc 放弃，失败恢复，留空还原', async ({ page, shot }) => {
    const name = page.locator('[data-key=p-seat] .cut');
    const edit = async (row, text, key = 'Enter') => { await right(page, row); await pick(page, '重命名'); await page.fill('#rename', text); await page.keyboard.press(key); };
    await right(page, '[data-key=p-seat]');
    await pick(page, '重命名');
    assert.equal(await page.evaluate(() => getSelection().toString() || document.activeElement.value), '图书馆预约');
    await shot('B2 就地改名');
    await page.fill('#rename', '预约系统');
    await page.evaluate(() => document.querySelector('#rename').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true })));
    assert.equal(await page.locator('#rename').count(), 1, '组字时不保存');
    await page.evaluate(() => demo.emit('agents.changed', { agents: [...demo.records.values()].filter((r) => r.session.live).map((r) => ({ ...r.session })) }));
    assert.equal(await page.inputValue('#rename'), '预约系统', '左栏更新不打断输入');
    await page.keyboard.press('Enter');
    assert.equal(await name.innerText(), '预约系统');
    assert.equal(await focused(page), 'p-seat');
    await page.waitForTimeout(700);
    assert.equal(await name.innerText(), '预约系统');
    await edit('[data-key=p-seat]', '不要这个', 'Escape');
    assert.equal(await name.innerText(), '预约系统');
    await edit('[data-key=p-seat]', '');
    await page.locator('[data-key=p-seat]', { hasText: '图书馆预约' }).waitFor();
    await page.evaluate(() => { demo.flags.sideError = 'name_invalid'; });
    await edit('[data-key=t-work]', '坏名字');
    await page.getByText('这个名字用不了，请换一个。').waitFor();
    assert.match(await page.innerText('[data-key=t-work]'), /工作/);
    await edit('#agents [data-key=a-s1]', '座位冲突');
    await page.locator('#bar h1', { hasText: '座位冲突' }).waitFor();
    await page.locator('#tree [data-key=s-s1]', { hasText: '座位冲突' }).waitFor();
    assert.deepEqual((await log(page, 'title')).at(-1), { sessionId: 's1', title: '座位冲突' });
  });

  test('置顶、未读、归档：排序和标记正确，归档可找回，打开后算已读', async ({ page, shot }) => {
    const rows = () => page.evaluate(() => [...document.querySelectorAll('#tree [data-proj=seat] ~ .item-row > .sess')].map((n) => n.dataset.id));
    const third = (await rows())[2];
    const at = `#tree [data-key=s-${third}]`;
    await right(page, at); await pick(page, '标为未读');
    await page.locator(`${at} .new`).waitFor();
    await right(page, at); await pick(page, '置顶');
    await page.waitForFunction((id) => document.querySelector('#tree [data-proj=seat] ~ .item-row > .sess').dataset.id === id, third);
    await shot('B3 置顶和未读');
    await page.click(at);
    await page.waitForFunction((s) => !document.querySelector(`${s} .new`), at);
    await right(page, at); await pick(page, '归档');
    await page.locator('[data-key=z-seat]', { hasText: '已归档（1）' }).waitFor();
    await page.waitForFunction((s) => !document.querySelector(s), at);
    await page.click('[data-key=z-seat]');
    await page.locator(`.archived [data-key=s-${third}]`).waitFor();
    await shot('B4 已归档');
    await right(page, `.archived [data-key=s-${third}]`); await pick(page, '取消归档');
    await page.waitForFunction(() => !document.querySelector('[data-key=z-seat]'));
    assert.ok((await rows()).includes(third));
  });

  test('归档：最近的会话和左栏都一点就收走，能撤销，已归档的找得回来', async ({ page, shot }) => {
    const recent = () => page.locator('#recentRows .item-row').evaluateAll((l) => l.map((n) => n.dataset.id));
    const say = page.locator('#recentNotes [data-note=archive]'), side = page.locator('#sideNotes [data-note=archive]');
    const idle = await page.evaluate(() => [...demo.records.values()].map((r) => r.session).filter((s) => s.projectId === 'seat' && !s.live && !s.archived).sort((a, b) => b.updatedAt - a.updatedAt).map((s) => s.id));
    // 最近的会话里要有能直接归档的：把两条的时间调到最新。
    await page.evaluate(([a, b]) => { demo.records.get(a).session.updatedAt = Date.now() + 2000; demo.records.get(b).session.updatedAt = Date.now() + 1000; demo.emit('history.changed', { projectId: 'seat' }); }, idle);
    await page.click('#newBtn');
    await page.waitForFunction((id) => document.querySelector('#recentRows .item-row')?.dataset.id === id, idle[0]);
    const row = page.locator('#recentRows .item-row').first();
    await page.mouse.move(5, 5);
    assert.equal(await row.locator('.acts').evaluate((n) => getComputedStyle(n).opacity), '0');
    await row.hover();
    assert.equal(await row.locator('.acts').evaluate((n) => getComputedStyle(n).opacity), '1');
    assert.equal(await row.locator('.when').evaluate((n) => getComputedStyle(n).visibility), 'hidden', '时间让出位置');
    const gap = await row.evaluate((n) => { const [who, put] = [n.querySelectorAll('.row > span')[1], n.querySelector('.put')].map((x) => x.getBoundingClientRect()); return put.left - who.right; });
    assert.ok(gap >= 0, `归档按钮不压住来源名 ${gap}`);
    await shot('G1 最近的会话 悬停');
    await row.locator('.put').click();
    await page.locator(`#tree [data-key=s-${idle[0]}]`).waitFor({ state: 'detached' });
    assert.ok(!(await recent()).includes(idle[0]));
    await say.getByText('已归档“').waitFor();
    assert.equal(await side.count(), 0, '从中间点的就说在中间');
    assert.equal(await page.locator('#recentRows :focus-visible').count(), 0, '鼠标点的不画焦点框');
    await shot('G6 鼠标归档后');
    // 键盘：Tab 到“归档”，回车，焦点交给顶上来的那一行。接着归档的算在一起，一次撤销。
    await page.focus(`[data-key=r-${idle[1]}]`); await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement.getAttribute('aria-label').slice(0, 3)), '归档：');
    await page.keyboard.press('Enter');
    await say.getByText('已归档 2 个会话').waitFor();
    assert.ok(await page.evaluate(() => Boolean(document.activeElement.closest('#recentRows'))), '焦点没有丢');
    assert.equal(await page.locator('#recentRows .row:focus-visible').count(), 1, '键盘操作要看得见焦点');
    const ring = await page.evaluate(() => { const r = document.activeElement.getBoundingClientRect(), t = document.activeElement.querySelector('.t').getBoundingClientRect(), b = document.activeElement.parentNode.querySelector('.put').getBoundingClientRect(); return [t.left - r.left, r.right - b.right, b.top - r.top, r.bottom - b.bottom]; });
    assert.ok(ring.every((x) => x >= 5), `焦点框离文字和按钮 ${ring}`);
    await page.locator('[data-do=recent-away]', { hasText: '已归档（2）' }).waitFor();
    await shot('G2 已归档，撤销');
    await say.locator('.do .link').click();
    await page.waitForFunction((ids) => ids.every((id) => document.querySelector(`#recentRows [data-id="${id}"]`)), idle.slice(0, 2));
    assert.equal(await page.locator('[data-do=recent-away]').count(), 0);
    await page.waitForFunction((ids) => ids.every((id) => !demo.records.get(id).session.archived), idle.slice(0, 2));

    // 左栏同一个手势；搜索里也不再出现；从这一页的“已归档”里恢复。
    const at = `#tree .item-row[data-id=${idle[0]}]`;
    await page.hover(at);
    await shot('G3 左栏 悬停');
    await page.click(`${at} .put`);
    await page.locator(at).waitFor({ state: 'detached' });
    const title = await page.evaluate((id) => demo.records.get(id).session.title, idle[0]);
    await page.fill('#q', title); await page.locator('#tree', { hasText: '没有匹配' }).waitFor();
    await page.fill('#q', '');
    await page.click('[data-do=recent-away]');
    await page.locator('.recent h3', { hasText: '已归档的会话' }).waitFor();
    await page.locator(`#recentRows [data-id=${idle[0]}] .put`).waitFor();
    await page.hover(`#recentRows [data-id=${idle[0]}]`);
    await shot('G4 已归档的会话');
    await page.click(`#recentRows [data-id=${idle[0]}] .put`);
    await page.locator('#recentRows', { hasText: '没有已归档的会话' }).waitFor();
    await page.locator(at).waitFor();
    await page.click('[data-do=recent-away]');
    // 右键菜单也有，和左栏是同一份。
    await page.click(`#recentRows [data-key=r-${idle[0]}]`, { button: 'right' });
    await pick(page, '归档');
    await page.locator(at).waitFor({ state: 'detached' });
    await say.getByText('已归档“').waitFor(); // 单独恢复过的不再算进这一批
    await say.locator('.do .link').click(); await say.getByText('已恢复').waitFor(); await page.locator(at).waitFor();
    // 读列表时刚好归档：晚到的旧列表不让那一行闪回来。
    await page.evaluate((s) => { window.back = 0; new MutationObserver(() => { if (window.gone && document.querySelector(s)) window.back++; if (!document.querySelector(s)) window.gone = true; }).observe(document.querySelector('#tree'), { childList: true, subtree: true }); demo.emit('history.changed', { projectId: 'seat' }); }, at);
    await page.evaluate((s) => document.querySelector(`${s} .put`).click(), at);
    await side.getByText('已归档“').waitFor(); await page.waitForTimeout(300);
    assert.deepEqual(await page.evaluate(() => [window.gone, window.back]), [true, 0]);
    await side.locator('.do .link').click(); await side.getByText('已恢复').waitFor(); await page.locator(at).waitFor();
    // 左栏收起时，从最近的会话归档照样看得见提示，也能撤销。
    await page.click('#sideToggle'); await page.waitForTimeout(300);
    await page.hover(`#recentRows [data-id=${idle[0]}]`); await page.click(`#recentRows [data-id=${idle[0]}] .put`);
    await say.getByText('已归档“').waitFor(); assert.ok(await say.isVisible());
    await shot('G7 左栏收起');
    await say.locator('.do .link').click(); await say.getByText('已恢复').waitFor(); await page.locator(`#recentRows .item-row[data-id=${idle[0]}]`).waitFor();
    await page.click('#sideToggle'); await page.locator(at).waitFor(); await page.waitForTimeout(300);
    // 没归档成：放回来并说明。
    await page.evaluate(() => { demo.flags.sideError = 'unavailable'; });
    await page.hover(at); await page.click(`${at} .put`);
    await page.locator('#toast.on').waitFor();
    await page.locator(at).waitFor();
    assert.equal(await side.getByText('已归档').count(), 0, '没成功就不说已归档');
    assert.equal(await page.evaluate((id) => Boolean(demo.records.get(id).session.archived), idle[0]), false);
  });

  test('归档 2：还在运行的先说明，选了“关闭并归档”才动', async ({ page, shot }) => {
    const at = '#tree .item-row[data-id=s4]';
    const state = () => page.evaluate(() => { const s = demo.records.get('s4').session; return [Boolean(s.live), Boolean(s.archived)]; });
    await page.hover(at); await page.click(`${at} .put`);
    await page.locator('#ask', { hasText: '还在运行' }).waitFor();
    await shot('G5 关闭并归档');
    assert.deepEqual(await page.locator('#ask button[value]').allInnerTexts(), ['取消', '关闭并归档']);
    await page.keyboard.press('Escape');
    await page.locator('#ask').waitFor({ state: 'detached' });
    assert.deepEqual(await state(), [true, false], '取消就什么都不动');
    await page.hover(at); await page.click(`${at} .put`);
    await page.click('#ask [value=yes]');
    await page.locator('#sideNotes [data-note=archive]', { hasText: '已关闭并归档' }).waitFor();
    assert.deepEqual(await state(), [false, true]);
    assert.equal(await page.locator('#sideNotes .side-note').count(), 1, '只说一次');
    await page.locator('#sideNotes [data-note=archive] .do .link', { hasText: '移回列表' }).click();
    await page.locator(at).waitFor();
    await page.waitForFunction(() => !demo.records.get('s4').session.archived);
    assert.deepEqual(await state(), [false, false], '移回列表不会重新运行');
    // 没关掉：不归档。
    await page.evaluate(() => { demo.flags.endError = 'unavailable'; });
    await page.hover('#tree .item-row[data-id=s1]'); await page.click('#tree .item-row[data-id=s1] .put');
    await page.click('#ask [value=yes]');
    await page.locator('#toast.on').waitFor();
    assert.ok(!await page.evaluate(() => demo.records.get('s1').session.archived));
  });

  test('容器账号分开显示，更换来源清单不自动改投其他账号', async ({ page }) => {
    const refresh = (ids) => page.evaluate((list) => demo.emit('sources.changed', { sources: list.map((id) => ({ id, name: id })) }), ids);
    await refresh(['cc60', 'cc70', 'cc101']);
    await page.click('#newBtn');
    const buttons = page.locator('[data-do=pick-source]');
    assert.deepEqual(await buttons.allTextContents(), ['cc60', 'cc70', 'cc101']);
    await page.click('[data-do=pick-source][data-id=cc70]');
    await page.fill('#input', '只给第二个账号的草稿');
    await refresh(['cc60']);
    await page.waitForFunction(() => document.querySelector('#input')?.disabled);
    assert.equal(await page.locator('[data-do=pick-source][aria-pressed=true]').count(), 0);
    await refresh(['cc60', 'cc70']);
    await page.waitForFunction(() => document.querySelector('#input')?.value === '只给第二个账号的草稿');
    assert.equal(await page.locator('[data-do=pick-source][aria-pressed=true]').textContent(), 'cc70');
  });

  test('没开 cc101：左栏说明以前的会话要怎么看到，不当成出错，别的来源出错照常说', async ({ page, shot }) => {
    const say = '以前的 cc101 会话要先开一个 cc101 才能看到，会话没有丢';
    const grp = page.locator('#tree .grp', { has: page.locator('[data-proj=seat]') });
    const load = async (history) => { await page.evaluate(async (h) => { demo.flags.history = h; await (await import('app/js/store.js')).store.loadHistory('seat'); }, history); };
    const hints = () => grp.locator('.hint-row').allInnerTexts();
    await load({ failed: ['cc101'], cc101NeedsWindow: true });
    await grp.getByText(say).waitFor();
    assert.deepEqual((await hints()).map((t) => t.trim()), [say], '只说一次，没有重试');
    assert.ok(await grp.locator('.sess-row').count() > 0, '别的会话照常在');
    // 文字完整，不被截断。
    assert.ok(await grp.locator('.past span').evaluate((n) => n.scrollWidth <= n.clientWidth + 1 && n.getBoundingClientRect().right <= document.querySelector('#tree').getBoundingClientRect().right));
    await shot('L6 没开 cc101');
    await load({ failed: ['cc101', 'codex'], cc101NeedsWindow: true });
    await grp.getByText('没读到 Codex 的会话').waitFor(); await grp.getByText(say).waitFor(); assert.equal(await grp.getByText('重试').count(), 1);
    // 一个会话都没有时也不说“还没有会话”。
    await load({ items: [], total: 0, failed: ['cc101'], cc101NeedsWindow: true });
    await page.waitForFunction(() => !document.querySelector('#tree .sess-row[data-id=s1]')); await grp.getByText(say).waitFor(); assert.equal(await grp.getByText('还没有会话').count(), 0);
    // cc101 是真的出错，照旧说没读到，能重试。
    await load({ failed: ['cc101'] });
    await grp.getByText('没读到 cc101 的会话').waitFor(); assert.equal(await grp.getByText(say).count(), 0);
    await load(null); await page.waitForFunction(() => !document.querySelector('#tree .hint-row'));
  });

  test('左栏会话行：按钮用到才显示，键盘进出、关菜单、重画都不丢焦点，焦点框不被裁', async ({ page, shot }) => {
    const at = '#tree .sess-row[data-id=s3]';
    const key = () => page.evaluate(() => document.activeElement.dataset.key);
    const drawn = () => page.evaluate((s) => document.querySelector(`${s} .acts`).checkVisibility(), at);
    const rename = async (title) => { await page.evaluate(async (t) => { (await import('app/js/store.js')).store.update({ id: 's3', title: t }); }, title); await page.locator(at, { hasText: title }).waitFor(); };
    await page.mouse.move(700, 400);
    assert.equal(await drawn(), false);
    // 高度不变，拖动和展开都靠它。
    assert.deepEqual(await page.evaluate(() => [...new Set([...document.querySelectorAll('#tree .sess-row')].map((n) => n.offsetHeight))]), [28]);
    await page.focus(`${at} .sess`); await page.keyboard.press('ArrowRight');
    assert.equal(await key(), 'os-s3'); assert.equal(await drawn(), true);
    assert.equal(await page.evaluate((s) => getComputedStyle(document.querySelector(s)).contentVisibility, at), 'visible');
    await shot('L5 行内焦点');
    // 打开菜单再退出，焦点回到“更多”。
    await page.keyboard.press('Enter'); await page.locator('#pop').waitFor(); await page.keyboard.press('Escape');
    assert.equal(await key(), 'os-s3');
    // 焦点在“更多”上时这一行重画。
    await rename('重画过的标题'); assert.equal(await key(), 'os-s3');
    // 菜单开着时重画，关掉以后也回得来。
    await page.keyboard.press('Enter'); await page.locator('#pop').waitFor();
    await rename('又重画了');
    await page.keyboard.press('Escape'); assert.equal(await key(), 'os-s3');
    // 归档按钮也进得去，走开就收起。
    await page.keyboard.press('ArrowRight'); assert.equal(await key(), 'sarchive-s3');
    await rename('归档按钮上重画'); assert.equal(await key(), 'sarchive-s3');
    await page.focus('#newBtn'); assert.equal(await drawn(), false);
    await page.hover(at); assert.equal(await drawn(), true);
    // 改名框的边不被裁。
    await page.focus(`${at} .sess`); await page.keyboard.press('F2');
    if (await page.locator('#tree .rename').count()) { assert.equal(await page.evaluate(() => document.querySelector('#tree .rename').closest('.sess-row')), null); await page.keyboard.press('Escape'); }
  });

  test('运行中：按文件夹固定排序，几个会话的能收起，一个的照旧', async ({ page, shot }) => {
    const rows = () => page.evaluate(() => [...document.querySelectorAll('#agents > *')].map((n) => (n.matches('.run-group') ? `[${n.querySelector('.cut').textContent} ${n.querySelector('.n').textContent}]` : n.dataset.id)));
    const live = (list) => page.evaluate((l) => demo.emit('agents.changed', { agents: l.map(([id, projectId, state = 'idle', more = {}]) => ({ id, projectId, source: 'pi', title: `标题 ${id}`, updatedAt: 1, live: true, state, ...more })) }), list);
    const head = (id) => page.locator(`#agents [data-key=r-${id}]`);
    const base = [['c1', 'recipe'], ['a1', 'seat'], ['b1', 'tide'], ['a2', 'seat']];
    await live([]); await live(base);
    const want = ['a1', 'a2', 'b1', 'c1'];
    assert.deepEqual(await rows(), want, '文件夹跟着项目列表');
    // 状态变、点选、后台换了次序都不挪。
    await live([['b1', 'tide', 'done'], ['a2', 'seat', 'waiting'], ['c1', 'recipe', 'running'], ['a1', 'seat']]);
    assert.deepEqual(await rows(), want);
    await page.evaluate(async () => { (await import('app/js/sidebar/index.js')).setCurrent('a2'); });
    assert.deepEqual(await rows(), want);
    // 只换变了的那一行。
    const kept = await page.evaluate(() => { const old = [...document.querySelectorAll('#agents > *')]; window.oldRows = old; return old.length; });
    await live([['b1', 'tide', 'done'], ['a2', 'seat', 'waiting'], ['c1', 'recipe', 'idle'], ['a1', 'seat']]);
    assert.equal(await page.evaluate(() => [...document.querySelectorAll('#agents > *')].filter((n) => window.oldRows.includes(n)).length), kept - 1);
    // 展开时每行都一样大，写文件夹名、来源、标题、状态；箭头只在第一行，一个会话的没有。
    assert.match(await page.innerText('#agents .agent[data-id=a2]'), /图书馆预约[\s\S]*Pi[\s\S]*标题 a2[\s\S]*等待确认/);
    const shape = (id) => page.locator(`#agents .agent-row[data-id=${id}]`).evaluate((n) => { const o = n.getBoundingClientRect(); return [n.querySelector('.fold .cut') || n.querySelector('.name'), n.querySelector('.who'), n.querySelector('.ttl'), n.querySelector('.word')].map((x) => { const q = x.getBoundingClientRect(), c = getComputedStyle(x); return [x.matches('.who, .word') ? q.right - o.left : q.left - o.left, q.top - o.top, q.height, c.fontSize, c.fontWeight, c.color].join(); }).concat(o.height).join(' '); });
    const current = (id) => page.evaluate(async (x) => { (await import('app/js/sidebar/index.js')).setCurrent(x); }, id);
    await current(null); await live(base);
    for (const id of ['a1', 'a2']) assert.equal(await shape(id), await shape('b1'), `${id} 和普通行一样`);
    await current('a2');
    assert.equal(await page.locator('#agents .fold').count(), 1);
    assert.equal(await page.locator('#agents .agent-row[data-id=a1] .fold').count(), 1);
    assert.match(await page.innerText('#agents .agent[data-id=b1]'), /潮位观测/);
    assert.equal(await page.locator('#agents [aria-expanded]').count(), 1);
    await shot('R1 运行中展开');
    // 新开的加在本文件夹末尾；后台重连空一下、临时编号换正式的，都回到原处。
    await live([['a3', 'seat'], ...base]); const three = ['a1', 'a2', 'a3', 'b1', 'c1'];
    assert.deepEqual(await rows(), three);
    await live([]); await live([['tmp-2', 'seat', 'idle', { provisional: true }], ['tmp-1', 'seat', 'idle', { provisional: true }], ['a3', 'seat'], ['b1', 'tide'], ['c1', 'recipe']]);
    await page.evaluate(() => { for (const n of [2, 1]) demo.emit('session.renamed', { from: `tmp-${n}`, session: { id: `a${n}`, projectId: 'seat', source: 'pi', title: `标题 a${n}`, updatedAt: 1, live: true, state: 'idle' } }); });
    assert.deepEqual(await rows(), three);
    await live([['x1', 'seat'], ['a3', 'seat'], ['a2', 'seat'], ['b1', 'tide'], ['c1', 'recipe']]);
    assert.deepEqual(await rows(), ['x1', 'a2', 'a3', 'b1', 'c1'], '同一个终端换了会话，接着用原来的位置');
    // 收起：键盘能用，说最要紧的状态，当前会话在里面有提示，不自动展开。
    const status = (list) => live([['a2', 'seat', list[0]], ['a3', 'seat', list[1]], ['b1', 'tide'], ['c1', 'recipe']]);
    await status(['idle', 'done']);
    await head('seat').focus(); await page.keyboard.press('Enter');
    assert.equal(await head('seat').getAttribute('aria-expanded'), 'false');
    assert.equal(await page.evaluate(() => document.activeElement.dataset.key), 'r-seat');
    assert.deepEqual(await rows(), ['[图书馆预约 2]', 'b1', 'c1']);
    assert.match(await head('seat').innerText(), /已完成/);
    await status(['running', 'done']); assert.match(await head('seat').innerText(), /运行中/);
    await status(['running', 'waiting']); assert.match(await head('seat').innerText(), /等待确认/);
    await status(['idle', 'idle']); assert.match(await head('seat').innerText(), /空闲/);
    assert.equal(await page.locator('#agents .run-group.has').count(), 1);
    assert.equal(await page.locator('#agents .run-group').evaluate((n) => n.offsetHeight), await page.locator('#agents .agent-row').first().evaluate((n) => n.offsetHeight), '收起后也是两行高');
    assert.match(await head('seat').innerText(), /2 个会话/);
    await status(['running', 'waiting']); assert.match(await head('seat').innerText(), /标题 a3/); await shot('R2 运行中收起');
    assert.equal(await head('seat').getAttribute('aria-expanded'), 'false');
    // 切会话按看到的顺序，从收起的文件夹接着往下。
    const seenIds = await page.evaluate(async () => (await import('app/js/sidebar/index.js')).visibleSessions());
    assert.deepEqual(seenIds.slice(-3), ['a2', 'b1', 'c1']);
    // 重开应用：收起和次序都在。
    const prefs = await page.evaluate(async () => { const { store } = await import('app/js/store.js'); return { ...store.prefs }; });
    assert.deepEqual(prefs.foldedRunning, ['seat']);
    await page.evaluate(async () => { const { store } = await import('app/js/store.js'); (await import('app/js/sidebar/running.js')).initRunning(); store.live.reverse(); });
    await status(['idle', 'idle']); assert.deepEqual(await rows(), ['[图书馆预约 2]', 'b1', 'c1']);
    await head('seat').click({ position: { x: 200, y: 40 } }); assert.deepEqual(await rows(), ['a2', 'a3', 'b1', 'c1']);
    // 点文件夹名只收起，不换会话；点这一行别处才打开。
    const opened = () => page.evaluate(() => document.querySelector('#agents .agent[aria-current]')?.dataset.id);
    assert.equal(await opened(), 'a2');
    const [name, hit] = [await page.locator('#agents .fold').boundingBox(), await page.locator('#agents .agent[data-id=a2]').boundingBox()];
    assert.ok(name.height >= 28 && name.width >= 60, `开关 ${name.width}×${name.height}`);
    await page.mouse.click(name.x + name.width - 4, name.y + 3); assert.deepEqual(await rows(), ['[图书馆预约 2]', 'b1', 'c1']); assert.equal(await page.locator('#agents .run-group.has').count(), 1);
    await head('seat').click(); assert.equal(await opened(), 'a2');
    assert.equal(await page.evaluate(([x, y]) => document.elementFromPoint(x, y).closest('button').dataset.do, [hit.x + 60, hit.y + 38]), 'open');
    // 键盘：↓ 不停在开关上，← 到开关，→ 回来。
    const key = () => page.evaluate(() => document.activeElement.dataset.key);
    await page.focus('#agents [data-key=a-a2]'); await page.keyboard.press('ArrowDown'); assert.equal(await key(), 'a-a3');
    await page.keyboard.press('ArrowUp'); await page.keyboard.press('ArrowLeft'); assert.equal(await key(), 'r-seat');
    await page.keyboard.press('ArrowRight'); assert.equal(await key(), 'a-a2');
    // 2 → 1 → 2：样式跟着换，选中的和焦点还在。
    await page.focus('#agents [data-key=a-a2]');
    await live([['a2', 'seat'], ['b1', 'tide'], ['c1', 'recipe']]);
    assert.deepEqual(await rows(), ['a2', 'b1', 'c1']); assert.match(await page.innerText('#agents .agent[data-id=a2]'), /图书馆预约/);
    assert.equal(await page.getAttribute('#agents .agent[aria-current]', 'data-id'), 'a2');
    assert.equal(await page.evaluate(() => document.activeElement.dataset.key), 'a-a2');
    await live([['a4', 'seat'], ['a2', 'seat'], ['b1', 'tide'], ['c1', 'recipe']]);
    assert.deepEqual(await rows(), ['a2', 'a4', 'b1', 'c1']);
    assert.equal(await page.evaluate(() => document.activeElement.dataset.key), 'a-a2');
    // 项目拖了次序就跟着变；同名不同路径各是各的；不在列表里的排最后。
    await page.evaluate(async () => { const { store } = await import('app/js/store.js'); const list = store.projects.filter((p) => p.id !== 'shift'); demo.emit('tree.changed', { tags: store.tags, projects: [{ ...store.project('shift'), name: '图书馆预约' }, ...list] }); });
    await live([['z1', 'nowhere'], ['z2', 'nowhere'], ['a2', 'seat'], ['a4', 'seat'], ['s1x', 'shift'], ['s2x', 'shift'], ['b1', 'tide']]);
    assert.deepEqual(await rows(), ['s1x', 's2x', 'a2', 'a4', 'b1', 'z1', 'z2']);
    assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('#agents .fold')].map((n) => n.dataset.id)), ['shift', 'seat', 'nowhere']);
    await head('shift').click(); assert.deepEqual(await rows(), ['[图书馆预约 2]', 'a2', 'a4', 'b1', 'z1', 'z2'], '同名的只收自己'); await head('shift').click();
    // 第一行的 × 照常。
    await page.hover('#agents .agent-row[data-id=a2]');
    assert.equal(await page.locator('#agents .agent[data-id=a2] .who').evaluate((n) => getComputedStyle(n).visibility), 'hidden');
  });

  test('左栏的横线：上下拖、键盘、双击恢复、记住，不随会话多少变，窗口变矮按比例缩', async ({ page, shot }) => {
    const parts = () => page.evaluate(() => ['projectsPart', 'runningPart'].map((id) => document.getElementById(id).offsetHeight));
    const near = (a, b, why) => assert.ok(Math.abs(a - b) <= 1, `${why}：${a} 和 ${b}`);
    const drag = async (by, from = 1) => { const g = await page.locator('#splitGrip').boundingBox(); await page.mouse.move(g.x + 80, g.y + from); await page.mouse.down(); await page.mouse.move(g.x + 80, g.y + from + by, { steps: 6 }); await page.mouse.up(); };
    const live = (n) => page.evaluate((k) => demo.emit('agents.changed', { agents: Array.from({ length: k }, (_, i) => ({ id: `n${i}`, projectId: 'seat', source: 'pi', title: `标题 ${i}`, updatedAt: 1, live: true, state: 'idle' })) }), n);
    const [top, low] = await parts(), all = top + low;
    near(low, all * 0.4, '默认四成');
    for (const n of [0, 1, 15]) { await live(n); assert.deepEqual(await parts(), [top, low], `${n} 个会话`); }
    assert.ok(await page.evaluate(() => { const a = document.querySelector('#agents'); return a.scrollHeight > a.clientHeight; }), '各自滚动');
    // 好抓：线上下都能拖，悬停看得出来，光标是上下拖。
    const g = await page.locator('#splitGrip').boundingBox();
    const grab = (dy) => page.evaluate(([x, y]) => document.elementFromPoint(x, y).id, [g.x + 80, g.y + dy]);
    for (const dy of [-4, 0, 12]) assert.equal(await grab(dy), 'splitGrip');
    await page.mouse.move(g.x + 80, g.y + 8);
    await page.waitForFunction(() => getComputedStyle(document.querySelector('#splitGrip'), '::after').opacity === '1');
    assert.equal(await page.locator('#splitGrip').evaluate((n) => getComputedStyle(n).cursor), 'row-resize');
    await drag(-100, 10); near((await parts())[1], low + 100, '拖多少走多少');
    assert.equal(await page.locator('#win.dragging, #win.dragging-y').count(), 0);
    await shot('L2 横线拖高');
    // 记住；重开还在。
    const kept = await page.evaluate(async () => (await import('app/js/store.js')).store.prefs.runningShare);
    near(kept * all, low + 100, '存的比例');
    await page.reload(); await page.locator('#agents .agent').first().waitFor(); near((await parts())[1], low + 100, '重开以后');
    // 窗口变矮按比例，变回来还是原样。
    const share = (await parts())[1] / all;
    await page.setViewportSize({ width: 1440, height: 640 }); const small = await parts(); near(small[1], (small[0] + small[1]) * share, '变矮');
    await page.setViewportSize({ width: 1440, height: 900 }); near((await parts())[1], low + 100, '变回来');
    // 两头都有最小高度。
    await drag(2000); assert.equal((await parts())[1], 96); await drag(-2000); assert.equal((await parts())[0], 120);
    await page.locator('#splitGrip').dblclick(); assert.deepEqual(await parts(), [top, low], '双击恢复');
    assert.equal(await page.evaluate(async () => (await import('app/js/store.js')).store.prefs.runningShare), null);
    await page.focus('#splitGrip'); await page.keyboard.press('ArrowUp'); near((await parts())[1], low + 24, '键盘');
    assert.match(await page.getAttribute('#splitGrip', 'aria-valuetext'), /运行中占 \d+%/);
    // 左右拖的那条不受影响。
    const w = await page.evaluate(() => document.querySelector('#side').offsetWidth);
    await page.focus('#sideGrip'); await page.keyboard.press('ArrowRight'); assert.equal(await page.evaluate(() => document.querySelector('#side').offsetWidth), w + 24);
  });

  test('以前的 cc101 会话：亲手展开才找，不被刷新吞掉；找到就列出来，没找到说原因能重试', async ({ page, shot }) => {
    const project = '#tree [data-proj=seat]';
    const grp = page.locator('#tree .grp', { has: page.locator('[data-proj=seat]') });
    const past = grp.locator('.past');
    const says = (text) => page.waitForFunction((t) => (document.querySelector('#tree .past')?.innerText.replace(/\s+/g, ' ').trim() || '') === t, text);
    const set = (flags) => page.evaluate((f) => Object.assign(demo.flags, f), flags);
    const asks = () => page.evaluate(() => demo.log.filter(([n]) => n === 'past').map(([, id, how]) => `${id} ${how}`));
    const reload = () => page.evaluate(() => demo.emit('history.changed', { projectId: 'seat' }));
    const flip = () => page.locator(`${project} [data-do=proj]`).first().click();
    // 后台不支持：照旧，展开也不发。
    await set({ past: { lag: 900 } }); await reload();
    await says('以前的 cc101 会话要先开一个 cc101 才能看到，会话没有丢');
    await flip(); await flip(); await page.waitForTimeout(150); assert.deepEqual(await asks(), []);
    await page.evaluate(async () => { (await import('app/js/store.js')).store.capabilities.cc101History = true; });
    // 自动展开、刷新都不找。
    await reload(); await says('查看 cc101 的旧会话'); await page.waitForTimeout(150); assert.deepEqual(await asks(), []);
    await shot('L9 查看旧会话');
    // 点一次就读，键盘也行，焦点不丢。
    await past.locator('button').focus(); await page.keyboard.press('Enter');
    await says('正在找以前的 cc101 会话'); assert.equal(await page.evaluate(() => document.activeElement.dataset.key), 'p-seat');
    await page.waitForFunction(() => !document.querySelector('#tree .past')); assert.deepEqual(await asks(), ['seat discover']);
    await page.evaluate(() => { demo.log.length = 0; demo.flags.past = { lag: 900 }; }); await reload(); await says('查看 cc101 的旧会话');
    // 展开时正好在刷新：等它读完照样找，别的会话一直在。
    await flip(); await set({ historyLag: 400 }); await reload(); await flip(); await set({ historyLag: 0 });
    await says('正在找以前的 cc101 会话'); assert.deepEqual(await asks(), ['seat discover']);
    assert.ok(await grp.locator('.sess-row').count() > 0); assert.equal(await grp.getByText('没读到').count(), 0); assert.equal(await past.locator('button').count(), 0);
    await shot('L7 正在找');
    await reload(); await flip(); await flip(); await page.waitForTimeout(100); assert.equal((await asks()).length, 1, '找的时候不重复发');
    await page.waitForFunction(() => !document.querySelector('#tree .past')); assert.equal((await asks()).length, 1);
    await reload(); await flip(); await flip(); await page.waitForTimeout(200); assert.equal((await asks()).length, 1, '找过了不再找');
    // 没找到：各说各的，能重试。
    for (const [error, text] of [['docker_unavailable', 'Docker 没有启动，启动以后才能找以前的 cc101 会话'], ['volume_unavailable', '没有找到保存 cc101 会话的 Docker 数据卷，暂时读不到以前的会话'], ['timeout', '找以前的 cc101 会话花了太久，没有找完'], ['someday', '没读到以前的 cc101 会话']]) {
      await set({ past: { lag: 50, error } }); await reload(); await flip(); await flip();
      await says(`${text} 重试`);
      if (error === 'docker_unavailable') await shot('L8 Docker 没启动');
    }
    await reload(); await page.waitForTimeout(150); await says('没读到以前的 cc101 会话 重试');
    await set({ past: { lag: 50 } }); await past.getByText('重试').click();
    await page.waitForFunction(() => !document.querySelector('#tree .past')); assert.equal((await asks()).at(-1), 'seat retry');
    // 用不了的不给重试。
    await set({ past: { lag: 50, error: 'unsupported' } }); await reload(); await flip(); await flip();
    await says('以前的 cc101 会话要先开一个 cc101 才能看到'); assert.equal(await past.locator('button').count(), 0);
    // 找得久了说一声，可以再试；先前那次晚到也不乱。
    await page.evaluate(async () => { (await import('app/js/store.js')).SLOW.past = 150; });
    await set({ past: { lag: 900, error: 'timeout' } }); await reload(); await flip(); await flip();
    await says('还在找以前的 cc101 会话，比平时久 重试');
    await set({ past: { lag: 1500 } }); await past.getByText('重试').click(); await says('正在找以前的 cc101 会话');
    await page.waitForTimeout(1000); assert.equal(await grp.getByText('花了太久').count(), 0);
    await page.waitForFunction(() => !document.querySelector('#tree .past'));
    // 点开时读不到：说原因，不再要求先开一个 cc101 窗口，能重试。
    for (const [code, text] of [['docker_unavailable', 'Docker 没有启动，启动以后才能看这个 cc101 会话。'], ['container_unavailable', '暂时读不到这个 cc101 会话的记录，请再试一次。']]) {
      await page.evaluate((c) => { demo.flags.readError = c; demo.flags.failRead.add('r2'); demo.open('r2'); }, code);
      await page.locator('#historyStatus', { hasText: text }).waitFor();
      await page.locator('#historyStatus button', { hasText: '重试' }).click(); await page.locator('#rows .msg').first().waitFor();
      await page.evaluate(() => demo.open('s1')); await page.locator('#bar', { hasText: '同一座位' }).waitFor();
    }
  });

  test('左栏三级：大小、粗细、缩进分明，竖线、吸顶、窄栏和对比度', async ({ page, shot }) => {
    await page.evaluate(() => { for (const n of document.querySelectorAll('#tree [data-do=tag][aria-expanded=false]')) n.click(); });
    const style = () => page.evaluate(() => {
      const of = (q) => { const n = document.querySelector(q), c = getComputedStyle(n); return { h: n.offsetHeight, size: c.fontSize, weight: c.fontWeight, pad: c.paddingLeft }; };
      return { tag: of('#tree .tag'), proj: of('#tree .proj:not(.child) .row'), sess: of('#tree .sess'), rail: getComputedStyle(document.querySelector('#tree .grp.open'), '::before').left };
    });
    assert.deepEqual(await style(), { tag: { h: 32, size: '14px', weight: '600', pad: '8px' }, proj: { h: 30, size: '13px', weight: '500', pad: '22px' }, sess: { h: 28, size: '13px', weight: '400', pad: '22px' }, rail: '15.5px' });
    assert.equal(await page.locator('#tree [data-key=t-none] .dot.none').count(), 1, '未分组是空心灰点');
    // 对比度：深浅两套，三级文字和灰字都要够。
    for (const theme of ['light', 'dark']) {
      await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
      const low = await page.evaluate(() => {
        const rgb = (v) => { const c = document.createElement('canvas').getContext('2d', { willReadFrequently: true }); c.fillStyle = v; c.fillRect(0, 0, 1, 1); return [...c.getImageData(0, 0, 1, 1).data].slice(0, 3); };
        const lum = (v) => { const [r, g, b] = rgb(v).map((x) => { x /= 255; return x <= .03928 ? x / 12.92 : ((x + .055) / 1.055) ** 2.4; }); return .2126 * r + .7152 * g + .0722 * b; };
        const back = lum(getComputedStyle(document.querySelector('.tag-row')).backgroundColor);
        return Math.min(...['.tag', '.tag .n', '.proj .row', '.sess', '.sess .src', '.sess .when'].map((q) => { const f = lum(getComputedStyle(document.querySelector(`#tree ${q}`)).color); return (Math.max(f, back) + .05) / (Math.min(f, back) + .05); }));
      });
      assert.ok(low >= 4.5, `${theme} 最低对比度 ${low.toFixed(2)}`);
      await shot(`L1 三级 ${theme}`);
    }
    await page.evaluate(() => { document.documentElement.dataset.theme = 'light'; });
    // 收起的分组没有竖线。
    const rail = (id) => page.evaluate((i) => getComputedStyle(document.querySelector(`#tree [data-grp=${i}]`), '::before').content, id);
    assert.notEqual(await rail('lab'), 'none');
    await page.click('[data-key=t-lab]'); assert.equal(await rail('lab'), 'none'); await page.click('[data-key=t-lab]');

    // 吸顶：往下滑时标题留在顶上，下一组来了自然顶掉；键盘走到的行不被标题盖住。
    await page.setViewportSize({ width: 1440, height: 640 });
    const top = () => page.evaluate(() => { const t = document.querySelector('#tree').getBoundingClientRect(); return document.elementFromPoint(t.left + 60, t.top + 10).closest('.tag-row')?.dataset.tag; });
    await page.evaluate(() => { document.querySelector('#tree').scrollTop = 90; }); assert.equal(await top(), 'work');
    await shot('L2 吸顶');
    await page.evaluate(() => { const t = document.querySelector('#tree'); t.scrollTop += document.querySelector('[data-grp=lab]').getBoundingClientRect().top - t.getBoundingClientRect().top + 4; }); assert.equal(await top(), 'lab');
    await page.evaluate(() => { document.querySelector('#tree').scrollTop = 1e6; });
    await page.evaluate(() => { const l = [...document.querySelectorAll('#tree button:not(.icon-btn)')]; l.at(-1).focus(); });
    for (let i = 0; i < 14; i++) {
      await page.keyboard.press('ArrowUp');
      const seen = await page.evaluate(() => { const b = document.activeElement.getBoundingClientRect(); return document.activeElement.contains(document.elementFromPoint(b.left + 50, b.top + b.height / 2)) && document.activeElement.contains(document.elementFromPoint(b.left + 50, b.top + 3)); });
      assert.ok(seen, `第 ${i} 次向上，焦点被盖住`);
    }
    // 吸在顶上时收起，标题留在原处。
    await page.evaluate(() => { document.querySelector('#tree').scrollTop = 90; });
    await page.evaluate(() => document.querySelector('[data-key=t-work]').click());
    const off = await page.evaluate(() => document.querySelector('[data-grp=work]').getBoundingClientRect().top - document.querySelector('#tree').getBoundingClientRect().top);
    assert.ok(Math.abs(off) < 2, `收起后标题离顶 ${off}`);
    await page.evaluate(() => document.querySelector('[data-key=t-work]').click());

    // 窄栏：缩进减半，先省来源名，标题和时间还在。
    await page.focus('#sideGrip'); for (let i = 0; i < 12; i++) await page.keyboard.press('ArrowLeft');
    await page.waitForFunction(() => document.querySelector('#side').offsetWidth <= 221);
    await page.waitForSelector('#tree.narrow');
    assert.equal((await style()).sess.pad, '15px');
    assert.equal(await page.locator('#tree .sess .src').first().isVisible(), false);
    assert.equal(await page.locator('#tree .sess .when').first().isVisible(), true);
    await shot('L3 窄栏');
  });

  test('左栏拖动：标题吸顶时也能放进这个分组，线画在真正的位置', async ({ page, shot }) => {
    await page.setViewportSize({ width: 1440, height: 800 });
    await page.evaluate(() => { document.querySelector('#tree').scrollTop = 90; });
    const box = await page.locator('#tree').boundingBox();
    const from = await page.evaluate(() => { const t = document.querySelector('#tree').getBoundingClientRect(); const n = [...document.querySelectorAll('.proj[data-tag=lab] > .row')].map((x) => x.getBoundingClientRect()).find((r) => r.top > t.top + 40 && r.bottom < t.bottom); return n && { x: n.left + 60, y: n.top + 12 }; });
    assert.ok(from, '研究里的项目看得见');
    await page.mouse.move(from.x, from.y); await page.mouse.down();
    await page.mouse.move(from.x, from.y - 20, { steps: 4 });
    // 停在吸顶标题的下半截，避开自动滚动的那一段。
    await page.mouse.move(box.x + 70, box.y + 30, { steps: 6 });
    await page.waitForFunction(() => document.querySelector('.tag-row.drop')?.dataset.tag === 'work');
    assert.equal(await page.locator('.drag-line:visible').count(), 0, '线会画在标题底下，不画');
    await shot('L4 拖到吸顶标题');
    await page.mouse.up();
    await page.waitForFunction(() => document.querySelectorAll('.proj[data-tag=lab]').length === 0 || document.querySelector('.proj[data-tag=work]').dataset.id !== 'seat');
    assert.equal(await page.evaluate(() => document.querySelector('.proj[data-tag=work]').dataset.id), await page.evaluate(() => demo.log.filter(([k]) => k === 'move').at(-1)[1].projectId));
  });

  test('颜色分组、工作树：子菜单可用，新建、打开、收起、删除都确认', async ({ page, shot }) => {
    await right(page, '[data-key=p-seat]');
    await page.locator('#pop [data-sub=color]').hover();
    await page.locator('#sub [aria-checked=true]', { hasText: '工作' }).waitFor();
    await shot('B5 颜色分组');
    await pick(page, '绿色');
    await page.locator('[data-key=t-green]').waitFor();
    assert.deepEqual((await log(page, 'move')).at(-1), { projectId: 'seat', tagId: 'green' });
    await right(page, '[data-key=p-seat]');
    await page.click('#pop [data-sub=color]');
    await pick(page, '不要颜色');
    await page.waitForFunction(() => document.querySelector('[data-proj=seat]').dataset.tag === 'none');
    assert.equal((await log(page, 'move')).at(-1).tagId, null);

    await page.evaluate(() => { demo.flags.failWorktrees = true; });
    await right(page, '[data-key=p-seat]'); await page.click('#pop [data-sub=worktree]');
    await page.locator('#sub', { hasText: '后台服务没有响应' }).waitFor();
    await page.keyboard.press('Escape'); await page.keyboard.press('Escape');
    await right(page, '[data-key=p-seat]'); await page.click('#pop [data-sub=worktree]');
    await page.locator('#sub', { hasText: 'hotfix/calendar' }).waitFor();
    await shot('B6 工作树');
    await pick(page, '新建工作树');
    await page.fill('#ask input', 'fix/login');
    await page.click('#ask [value=yes]');
    const child = page.locator('.proj.child', { hasText: 'fix/login' });
    await child.waitFor();
    await page.locator('.start').waitFor();
    await right(page, '[data-key=p-seat]'); await pick(page, '收起工作树');
    assert.equal(await child.count(), 0);
    await right(page, '[data-key=p-seat]'); await pick(page, '展开工作树（1）');
    await child.waitFor();
    await page.evaluate(() => { demo.flags.dirty = 3; });
    await right(page, '.proj.child > .row'); await pick(page, '删除工作树');
    await page.click('#ask [value=yes]');
    await page.locator('#ask', { hasText: '3 个文件还没有提交' }).waitFor();
    assert.equal(await page.evaluate(() => document.activeElement.value), 'no', '默认停在取消');
    await shot('B7 删除前再确认');
    await page.click('#ask [value=yes]');
    await page.waitForFunction(() => !document.querySelector('.proj.child'));
    assert.deepEqual((await log(page, 'wt-remove')).map((x) => Boolean(x.force)), [false, true]);
  }, { without: 'tagManage' });

  test('关闭项目、结束会话：取消什么都不做，确认后带标记并换到别处', async ({ page, shot }) => {
    await right(page, '#agents [data-key=a-s1]'); await pick(page, '结束会话');
    await page.click('#ask [value=no]');
    assert.equal((await log(page, 'end')).length, 0);
    await right(page, '#agents [data-key=a-s1]'); await pick(page, '结束会话');
    await page.click('#ask [value=yes]');
    await page.waitForFunction(() => !document.querySelector('#agents [data-key=a-s1]'));
    assert.deepEqual(await log(page, 'end'), [{ sessionId: 's1', confirm: true }]);
    await right(page, '[data-key=p-seat]'); await pick(page, '关闭项目');
    await shot('B8 关闭项目');
    assert.match(await page.innerText('#ask'), /不会删除文件[\s\S]*一起停止[\s\S]*导出每周入座率/);
    await page.click('#ask [value=yes]');
    await page.waitForFunction(() => !document.querySelector('[data-proj=seat]'));
    await page.locator('.start').waitFor();
    assert.equal((await log(page, 'close'))[0].confirm, true);
    await page.fill('#input', '还能继续用');
  }, { without: 'projectRemove' });

  test('结束会话：说清中断和排队，排队的放回草稿；有变化再问，结果不明不重来', async ({ page, shot }) => {
    const end = async () => { await right(page, '#agents [data-key=a-t1]'); await pick(page, '结束会话'); await page.locator('#ask').waitFor(); };
    const said = () => page.innerText('#ask');
    const yes = () => page.click('#ask [value=yes]');
    const input = (want) => page.waitForFunction((v) => document.querySelector('#input').value === v, want);
    const queue = (...texts) => page.evaluate((list) => demo.patch('t1', { queue: list.map((text, i) => ({ id: `q${i}`, clientId: `c${i}`, text, delivery: 'queue', removable: true })) }), texts);
    const toast = (text) => page.locator('#toast.on', { hasText: text }).waitFor();
    await page.click('.agent[data-id=t1]'); await page.locator('#rows .msg', { hasText: '缺测' }).first().waitFor(); await page.locator('#input:enabled').waitFor();
    await page.evaluate(() => { demo.flags.termDraft = true; });
    await end();
    assert.match(await said(), /不删除会话记录。结束后左栏里还能找到它，接着聊[\s\S]*终端输入框里可能还有没发出的字/);
    await page.click('#ask [value=no]');
    await page.evaluate(() => { demo.flags.termDraft = false; });
    await page.evaluate(() => demo.patch('t1', { state: 'waiting' }));
    await end(); assert.match(await said(), /它在等你确认，结束会中断这一轮/); await page.click('#ask [value=no]');
    await page.evaluate(() => demo.patch('t1', { state: 'running' }));
    await queue('排队一', '排队二');
    await page.fill('#input', '写了一半');
    await end();
    assert.match(await said(), /它正在运行，结束会中断这一轮[\s\S]*还有 2 条排队的消息不会发出，文字会放回输入框/);
    await shot('Q1 结束会话');
    // 问的时候队列变了：不结束，重新取、再问一次；刚写的不动。
    await queue('排队一');
    await yes();
    await page.locator('#ask', { hasText: '刚才它有了变化' }).waitFor();
    assert.match(await said(), /还有 1 条/);
    await page.click('#ask [value=no]');
    await input('写了一半');
    assert.equal(await page.evaluate(() => demo.records.get('t1').session.live), true);
    // 明说没结束：放回去的拿掉。
    for (const [code, say] of [['too_large', '先处理排队的消息'], ['history_launch_failed', '备用的终端标签']]) {
      await page.evaluate((c) => { demo.flags.endError = c; }, code);
      await end(); await yes(); await toast(say); await input('写了一半');
    }
    // 结果不明：留着草稿，不重来。
    await page.evaluate(() => { demo.flags.endError = 'timeout'; });
    await end(); await yes(); await toast('请先看左栏里它还在不在');
    await input('写了一半\n\n排队一');
    assert.equal((await log(page, 'end')).length, 4);
    // 结束成了；等的时候又写的字也在，之后重开不再说“没有发出”。
    await page.fill('#input', '写了一半');
    await page.evaluate(() => { demo.flags.endLag = 1500; });
    await end(); await yes();
    await input('写了一半\n\n排队一');
    await page.locator('#input').press('End'); await page.locator('#input').pressSequentially('，再加一句');
    await page.locator('#sideNotes .side-note', { hasText: '1 条排队的文字放回了输入框' }).waitFor();
    await page.waitForFunction(() => !document.querySelector('#agents [data-key=a-t1]'));
    await input('写了一半\n\n排队一，再加一句');
    // 重读记录的那一会儿照样能打字，字和焦点都不丢。会话已经结束，这时点发送只记下这次点击，核对完才恢复并发出，所以按钮不锁。
    await page.evaluate(() => { demo.flags.openLag = 900; demo.emit('session.reset', { sessionId: 't1' }); });
    await page.locator('#historyStatus', { hasText: '核对身份，可以先写消息' }).waitFor();
    await page.keyboard.type('。');
    assert.deepEqual(await page.evaluate(() => [document.activeElement.id, document.querySelector('#send').disabled, demo.log.some(([n]) => n === 'send')]), ['input', false, false]);
    await page.locator('#historyStatus', { hasText: '会话已关闭，发送时会自动恢复' }).waitFor();
    await page.evaluate(() => { demo.flags.openLag = 0; });
    await input('写了一半\n\n排队一，再加一句。');
    await page.waitForFunction(() => demo.drafts.get('t1')?.text === '写了一半\n\n排队一，再加一句。');
    await page.evaluate(() => demo.emit('session.reset', { sessionId: 't1' }));
    await page.waitForTimeout(3300);
    assert.equal(await page.locator('.queue').count(), 0);
    assert.deepEqual(new Set((await log(page, 'end')).map((x) => x.confirm)), new Set([true]));
  });

  test('运行中的 ×：悬停才有，空闲的直接结束并能重新打开，在跑的先问', async ({ page, shot }) => {
    const row = (id) => page.locator(`#agents .agent-row[data-id=${id}]`);
    const x = (id) => row(id).locator('.end');
    const seen = (el) => el.evaluate((n) => { let o = 1; for (let e = n; e; e = e.parentElement) o *= Number(getComputedStyle(e).opacity); return o > 0 && getComputedStyle(n).visibility === 'visible'; });
    const box = (el) => el.evaluate((n) => { const r = n.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round); });
    const note = page.locator('#sideNotes .side-note');
    const reopen = note.getByText('重新打开', { exact: true });
    const flag = (change) => page.evaluate((c) => Object.assign(demo.flags, c), change);
    const current = () => page.innerText('#bar h1');
    await page.click('.agent[data-id=t1]'); await page.locator('#rows .msg', { hasText: '缺测' }).first().waitFor();
    await page.evaluate(() => demo.patch('t1', { state: 'idle' }));
    await page.mouse.move(700, 300);
    assert.equal(await seen(x('s4')), false); assert.equal(await seen(x('t1')), false, '选中的行平时也没有');
    const parts = ['.st', '.ttl'].map((c) => row('s4').locator(c)); // 在文件夹行下面：来源和状态那一块让给 ×
    const was = await Promise.all(parts.map(box));
    await row('s4').hover();
    assert.equal(await seen(x('s4')), true); assert.equal(await seen(row('s4').locator('[data-do=menu]')), false, '鼠标只看到一个 ×');
    assert.equal(await seen(row('s4').locator('.who')), false);
    assert.deepEqual(await Promise.all(parts.map(box)), was, '其他文字不动');
    const [, , w, h] = await box(x('s4'));
    assert.ok(w >= 24 && h >= 24);
    await shot('S1 悬停出现 ×');
    // 空闲：不问，马上变灰，结束后给“重新打开”，不切换会话。
    const title = await current();
    await flag({ endLag: 1200 });
    await x('s4').click();
    await page.locator('#agents .agent-row.ending[data-id=s4]', { hasText: '正在关闭' }).waitFor();
    assert.equal(await page.locator('#ask').count(), 0);
    await reopen.waitFor();
    assert.match(await note.innerText(), /已结束“导出每周入座率”/);
    assert.equal(await row('s4').count(), 0); assert.equal(await current(), title);
    assert.equal(await page.locator('#tree [data-key=s-s4]').count(), 1, '历史里还在');
    await shot('S2 已结束，可以重新打开');
    // 还在退出：说清楚，按钮留着，不自动重试。
    await flag({ endLag: 0, reopenError: 'still_exiting', reopenLag: 1200 });
    await reopen.click();
    await note.getByText('正在重新打开“导出每周入座率”').waitFor();
    assert.equal(await reopen.count(), 0);
    await note.getByText('上一个还在退出，请稍后再试').waitFor();
    await page.waitForTimeout(500);
    assert.equal((await log(page, 'reopen')).length, 1);
    await flag({ reopenError: 'history_ambiguous', reopenLag: 10 });
    await reopen.click();
    await note.getByText('有多个终端在用这条记录', { exact: false }).waitFor();
    assert.equal((await log(page, 'reopen')).length, 2);
    await flag({ reopenError: 'history_identity_pending' });
    await reopen.click();
    await note.getByText('正在重新打开“导出每周入座率”').waitFor();
    assert.equal(await reopen.count(), 0);
    await row('s4').waitFor();
    await note.getByText('已重新打开“导出每周入座率”').waitFor();
    assert.equal((await log(page, 'reopen')).length, 4);
    // 太久没好先说一声；不确定的不给按钮。
    await page.evaluate(async () => { (await import('app/js/ending.js')).WAIT.reopen = 200; Object.assign(demo.flags, { reopenError: 'timeout', reopenLag: 2500 }); });
    await row('s4').hover(); await x('s4').click(); await reopen.click();
    await note.getByText('还没打开好，好了会出现在“运行中”里').waitFor();
    await note.getByText('不要重复操作').waitFor();
    assert.equal(await reopen.count(), 0);
    await note.getByRole('button', { name: '收起提示' }).click();
    // 核实不了能不能重新打开的不给按钮；窗格关了进程还在，如实说。
    await flag({ reopenLag: 0, endReply: { reopen: false, exiting: true } });
    const live = await page.locator('#agents .agent-row').count();
    const idle = await page.evaluate(() => [...demo.records.values()].find((r) => r.session.live && r.session.state === 'idle' && r.session.id !== 't1').session.id);
    await row(idle).hover(); await x(idle).click();
    await note.getByText('它还在退出，可稍后从左栏历史里打开').waitFor();
    assert.equal(await reopen.count(), 0);
    assert.equal(await page.locator('#agents .agent-row').count(), live - 1);
    // 正在运行的先问，默认停在取消；没结束成恢复原样。
    await flag({ endReply: {} });
    await page.evaluate(() => demo.patch('t1', { state: 'running' }));
    await row('t1').hover(); await x('t1').click();
    await page.locator('#ask', { hasText: '它正在运行，结束会中断这一轮' }).waitFor();
    assert.equal(await page.evaluate(() => document.activeElement.value), 'no');
    await flag({ endError: 'history_launch_failed' });
    await page.click('#ask [value=yes]');
    await page.locator('#toast.on', { hasText: '没有结束' }).waitFor();
    assert.match(await row('t1').innerText(), /运行中/);
    // 键盘：→ 到更多，再 → 到 ×；结束当前会话后留在它的聊天记录，焦点给顶上来的一行。
    await page.evaluate(() => demo.patch('t1', { state: 'idle' }));
    await page.click('#bar [data-id=term]'); await page.locator('#term').waitFor();
    await page.focus('#agents [data-key=a-t1]'); await page.keyboard.press('ArrowRight'); await page.keyboard.press('ArrowRight');
    assert.equal(await focused(page), 'x-t1'); assert.equal(await seen(x('t1')), true);
    await page.keyboard.press('Enter');
    await row('t1').waitFor({ state: 'detached' });
    await page.locator('#rows .msg', { hasText: '缺测' }).first().waitFor();
    assert.equal(await current(), title); assert.match(await focused(page), /^a-/);
    await page.locator('#input:enabled').waitFor();
    // 重新打开后接着看同一个会话；左栏收起时，从命令面板结束，提示在窗口底部，也带按钮。
    await page.evaluate(() => demo.flags.failRead.add('t1'));
    await reopen.click();
    await page.locator('#now', { hasText: '正在重新打开' }).waitFor();
    await row('t1').waitFor();
    await note.getByText('已重新打开', { exact: false }).waitFor();
    assert.equal(await page.locator('.err[role=alert]').count(), 0);
    await page.locator('#rows .msg', { hasText: '缺测' }).first().waitFor();
    await page.locator('#input:enabled').waitFor();
    await page.click('#sideToggle');
    await page.keyboard.press('Meta+Shift+p'); await page.locator('#pop.wide').waitFor(); await page.keyboard.type('结束会话'); await page.keyboard.press('Enter');
    await page.locator('#toast.on', { hasText: '已结束' }).getByText('重新打开', { exact: true }).click();
    await page.locator('#toast.on', { hasText: '已重新打开' }).waitFor();
    assert.equal(await current(), title);
  });

  test('拖动：换先后、换分组，Esc 取消，不误触展开', async ({ page, shot }) => {
    const box = async (s) => page.locator(s).boundingBox();
    const drag = async (from, to, part, drop = true) => {
      const a = await box(from);
      await page.mouse.move(a.x + 60, a.y + a.height / 2);
      await page.mouse.down();
      await page.mouse.move(a.x + 70, a.y + a.height / 2 + 8, { steps: 3 });
      const b = await box(to);
      await page.mouse.move(b.x + 80, b.y + b.height * part, { steps: 6 });
      if (drop) await page.mouse.up();
    };
    await page.click('[data-key=p-seat]'); // 收起，几个项目都看得到
    assert.deepEqual(await order(page, 'work'), ['seat', 'shift']);
    await drag('[data-key=p-shift]', '[data-key=p-seat]', 0.2, false);
    await page.locator('.drag-line:visible').waitFor();
    await shot('B9 拖动项目');
    await page.mouse.up();
    await page.waitForFunction(() => document.querySelector('.proj').dataset.id === 'shift');
    assert.deepEqual(await log(page, 'move'), [{ projectId: 'shift', before: 'seat' }]);
    assert.equal(await page.getAttribute('[data-key=p-shift]', 'aria-expanded'), 'false', '拖完不展开');
    await drag('[data-key=p-shift]', '[data-key=p-tide]', 0.9);
    await page.waitForFunction(() => document.querySelector('[data-proj=shift]').dataset.tag === 'lab');
    assert.deepEqual(await order(page, 'lab'), ['tide', 'shift', 'survey']);
    await drag('[data-key=p-shift]', '[data-key=p-seat]', 0.2, false);
    await page.keyboard.press('Escape');
    await page.mouse.up();
    assert.equal((await log(page, 'move')).length, 2);
    assert.equal(await page.locator('.drag-ghost, .drag-line').count(), 0);
    await page.click('[data-key=p-shift]');
    assert.equal(await page.getAttribute('[data-key=p-shift]', 'aria-expanded'), 'true', '之后点击正常');
    await right(page, '[data-key=p-shift]'); await pick(page, '上移');
    await page.waitForFunction(() => document.querySelector('.proj[data-tag=lab]').dataset.id === 'shift');
  });

  test('命令面板和快捷键表：可搜索，只列能用的，键盘执行', async ({ page, shot }) => {
    await page.focus('#input');
    await page.keyboard.press('Meta+Shift+p');
    await page.locator('#pop.wide').waitFor();
    assert.doesNotMatch(await page.innerText('#pop'), /后退|回到聊天/, '用不上的不列');
    await shot('B10 命令面板');
    await page.keyboard.type('快捷');
    assert.equal(await page.locator('#pop .row.next').innerText().then((t) => t.split('\n')[0]), '快捷键');
    await page.keyboard.press('Enter');
    await page.locator('#ask.sheet').waitFor();
    assert.match(await page.innerText('#ask'), /⇧⌘P[\s\S]*取回上一条/);
    await shot('B11 快捷键表');
    await page.keyboard.press('Escape');
    assert.equal(await focused(page), 'input');
    await page.keyboard.press('Meta+/');
    await page.locator('#ask.sheet').waitFor();
    await page.click('#ask header button');
    await page.keyboard.press('Meta+Shift+p');
    await page.keyboard.type('重命名');
    await page.keyboard.press('Enter');
    await page.fill('#rename', '新标题');
    await page.keyboard.press('Enter');
    await page.locator('#bar h1', { hasText: '新标题' }).waitFor();
  });

  test('前进后退、切会话：顺序对，跳过关掉的', async ({ page }) => {
    const now = () => page.innerText('#bar h1');
    const titles = [await now()];
    for (const id of ['t1', 'g1']) { await page.click(`.agent[data-id=${id}]`); await page.waitForFunction((i) => document.querySelector('.agent[aria-current]')?.dataset.id === i, id); titles.push(await now()); }
    await page.keyboard.press('Meta+[');
    assert.equal(await now(), titles[1]);
    await page.keyboard.press('Meta+[');
    assert.equal(await now(), titles[0]);
    await page.keyboard.press('Meta+[');
    assert.equal(await now(), titles[0], '到头不动');
    await page.keyboard.press('Meta+]');
    await page.keyboard.press('Meta+]');
    assert.equal(await now(), titles[2]);
    await page.click('#tree [data-key=s-s1]');
    await page.keyboard.press('Meta+Alt+ArrowDown');
    const next = await page.evaluate(() => { const l = [...document.querySelectorAll('#tree .sess[data-do=open]')]; return l[l.findIndex((n) => n.dataset.id === 's1') + 1].dataset.id; });
    assert.equal(await page.getAttribute('#tree .sess[aria-current]', 'data-id'), next);
    await page.keyboard.press('Meta+Alt+ArrowUp');
    assert.equal(await page.getAttribute('#tree .sess[aria-current]', 'data-id'), 's1');
  });

  test('聊天内查找：跨标签匹配，往前翻，高亮，Esc 回输入框', async ({ page, shot }) => {
    await page.keyboard.press('Meta+f');
    await page.fill('#findText', '抢座');
    await page.locator('.find-bar .say', { hasText: '条' }).waitFor();
    assert.ok(await page.evaluate(() => CSS.highlights.get('found-now').size) > 0);
    await shot('B12 聊天内查找');
    await page.fill('#findText', '绝对没有这句');
    await page.getByText('没有找到').waitFor();
    await page.keyboard.press('Escape');
    assert.equal(await page.locator('.find-bar').count(), 0);
    assert.equal(await focused(page), 'input');
    // 只在很早的消息里出现，要自己往前翻
    await page.click('[data-scene=long]');
    await ready(page, '批照片');
    await page.keyboard.press('Meta+f');
    await page.fill('#findText', '第 2400 批');
    await page.locator('.find-bar .say', { hasText: '第 1 条' }).waitFor();
    await page.waitForFunction(() => { const r = [...CSS.highlights.get('found-now')][0]?.getBoundingClientRect(); const b = document.querySelector('#scroll').getBoundingClientRect(); return r && r.top > b.top + 40 && r.bottom < b.bottom; });
  });

  test('只重画变了的：左栏换一行，长差异分段，收起左栏不逐帧排版', async ({ page }) => {
    const swapped = await page.evaluate(() => {
      demo.patch('s2', { state: 'running' }); // 先让它在运行，下面只量状态变化
      const rows = () => [...document.querySelectorAll('#tree .grp > *, #agents > *')];
      const before = new Set(rows());
      demo.patch('s2', { state: 'done' });
      return [rows().filter((n) => !before.has(n)).map((n) => n.dataset.id), rows().length];
    });
    assert.ok(swapped[1] > 10);
    assert.ok(swapped[0].length >= 1 && swapped[0].every((id) => id === 's2'), `换掉了 ${swapped[0]}`);
    // 顺序和内容要与从头画的一致。
    const same = await page.evaluate(() => { const t = document.querySelector('#tree'), now = t.innerHTML; t.shownRows = undefined; demo.patch('s2', { state: 'running' }); demo.patch('s2', { state: 'done' }); return now === t.innerHTML; });
    assert.ok(same);

    await page.evaluate(() => demo.open('s3')); await ready(page, '座位图');
    await page.evaluate(() => {
      const diff = Array.from({ length: 1000 }, (_, i) => `${i % 2 ? '+' : ' '}第 ${i} 行${i === 900 ? '宽'.repeat(400) : ''}`).join('\n');
      demo.patch('s3', { ops: [{ op: 'upsert', message: { id: 'big', role: 'assistant', state: 'done', blocks: [{ id: 'f', type: 'files', files: [{ path: 'a.py', added: 1, removed: 0, diff: '+只有一行' }, { path: 'b.py', added: 500, removed: 0, diff }] }] } }] });
    });
    const row = page.locator('[data-id=big]');
    assert.equal(await row.locator('.diff span').count(), 0, '没展开就不生成');
    await row.locator('[data-do=diff]').nth(1).click();
    assert.equal(await row.locator('.diff .part').count(), 5);
    assert.equal(await row.locator('.diff span').count(), 1000);
    const size = await row.locator('.diff').nth(1).evaluate((n) => [n.firstChild.offsetHeight, n.scrollWidth]);
    assert.equal(size[0], 20000);
    assert.ok(size[1] > 400 * 12, '横向宽度按最长的一行算');
    await row.locator('[data-do=diff]').nth(0).click();
    assert.equal(await row.locator('.diff').nth(0).innerText(), '+只有一行');

    const widths = await page.evaluate(async () => {
      const main = document.querySelector('#main'), seen = new Set(), xs = new Set();
      document.querySelector('#sideToggle').click();
      for (let i = 0; i < 6; i++) { await new Promise((r) => requestAnimationFrame(r)); seen.add(main.offsetWidth); xs.add(Math.round(main.getBoundingClientRect().x)); }
      return [seen.size, xs.size];
    });
    assert.equal(widths[0], 1, '宽度一次到位');
    assert.ok(widths[1] > 1, '仍然有滑动');
    await page.waitForFunction(() => { const x = (s) => document.querySelector(s).getBoundingClientRect().x; return x('#main') === x('#win'); });
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('#side')).visibility), 'hidden');
  });

  test('能力没开：左栏只剩不需要宿主支持的动作，不能拖', async ({ page }) => {
    await page.click('[data-id=current].agent', { button: 'right' });
    assert.deepEqual((await page.innerText('#pop')).split('\n').filter(Boolean), ['打开聊天', '打开终端']);
    await page.keyboard.press('Escape');
    await page.click('[data-key=p-p]', { button: 'right' });
    assert.doesNotMatch(await page.innerText('#pop'), /重命名|关闭|颜色|工作树|VS Code|移/);
  }, { navigation: true, ready: 'releaseInit' });
}
