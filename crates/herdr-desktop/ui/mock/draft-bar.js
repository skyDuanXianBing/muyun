// 浏览器演示时顶部的黄条：切换场景、模拟 agent 的动作。不属于应用。
const SCENES = [['chat', '等待确认'], ['files', '文件链接'], ['new', '新会话'], ['loading', '历史读取中'], ['error', '读取失败'], ['empty', '没有历史会话'], ['long', '5000 条']];

export function mountDraftBar(demo) {
  const root = document.documentElement;
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: 'mock/mock.css' }));
  const bar = document.createElement('div');
  bar.className = 'draft';
  bar.innerHTML = `<b>演示</b>${SCENES.map(([k, n]) => `<button data-scene="${k}">${n}</button>`).join('')}<b>模拟</b><button data-act="allow">在终端里点允许</button><button data-act="lose">一个项目的磁盘断开</button><button data-act="edit">agent 改了打开的文件</button><button data-act="resume" aria-pressed="false">恢复会失败</button><button data-act="refuse" data-code="terminal_draft">下次发送：终端有草稿</button><button data-act="refuse" data-code="status_unknown">下次发送：状态不明</button><button data-act="choice">选择题</button><button data-act="diff">确认改动</button><button data-act="tasks">后台任务</button><button data-act="quota">用量额度</button><button data-act="touch">改动又变了</button><span id="draftNote"></span>`;
  document.body.prepend(bar);
  const lights = Object.assign(document.createElement('div'), { className: 'lights' });
  lights.innerHTML = '<i></i><i></i><i></i>';
  document.getElementById('win').prepend(lights);
  root.classList.add('demo');
  bar.addEventListener('click', (e) => {
    const { scene, act } = e.target.dataset;
    if (scene) demo.scene(scene);
    if (act === 'allow') demo.allow();
    if (act === 'edit') demo.editWatched();
    if (act === 'refuse') demo.flags.refuse = { code: e.target.dataset.code, clearable: true };
    if (act === 'lose') demo.lose('photo', 'offline');
    if (act === 'choice') demo.ask('choice');
    if (act === 'diff') demo.ask('edit');
    if (act === 'tasks') demo.tasks(demo.shown);
    if (act === 'quota') demo.quota(demo.shown);
    if (act === 'touch') demo.touch();
    if (act === 'resume') { demo.flags.failResume = !demo.flags.failResume; e.target.setAttribute('aria-pressed', String(demo.flags.failResume)); }
  });
  return (text) => { document.getElementById('draftNote').textContent = text; };
}
