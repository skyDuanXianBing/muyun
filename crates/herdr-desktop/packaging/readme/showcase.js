// 只给 README 拍图用：在演示数据上拿掉检查专用的条目，再摆出几个同时在跑的会话。不打包进应用。
import { fs } from './files.js'; // 先建好文件，再动项目清单
import { DRAFT_SESSIONS, PROJECTS } from './data.js';
import { createHost as demoHost } from './index.js';

const cut = (list, drop) => { for (let i = list.length; i--;) if (drop(list[i])) list.splice(i, 1); };
cut(PROJECTS, (p) => p.id === 'sand');
cut(DRAFT_SESSIONS, (s) => ['x1', 'f3'].includes(s.id));
const SEAT = PROJECTS[0].path;
for (const name of ['docs/不可信示例.md', 'docs/会议 12:30.md', 'data/slow.txt', 'data/keys.txt', 'data/server.log']) fs.remove(`${SEAT}/${name}`);

const running = { s4: 'running', h1: 'running', h2: 'done', t1: 'idle' };
for (const s of DRAFT_SESSIONS) if (running[s.id]) s.state = running[s.id];
Object.assign(DRAFT_SESSIONS.find((s) => s.id === 's4'), { when: '4 分', doing: '正在运行 python manage.py test', sec: 18 });
Object.assign(DRAFT_SESSIONS.find((s) => s.id === 'h1'), { when: '1 分', doing: '正在修改 src/swap.ts', sec: 65 });
Object.assign(DRAFT_SESSIONS.find((s) => s.id === 'h2'), { when: '9 分' });

export async function createHost(emit) {
  const host = await demoHost(emit);
  const { files } = globalThis.demo.repos.seat;
  cut(files, (f) => f.area === 'conflict' || /[<>]|seats\.json|dump\.sql|legacy/.test(f.path));
  return host;
}
