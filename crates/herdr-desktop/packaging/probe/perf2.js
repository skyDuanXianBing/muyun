// Probe only. Evaluate once inside the private WK fixture, not in a user window.
// No titles, paths, IDs, user text, or per-event IPC in the measurement loop.
(async () => {
  const { Panel } = await import('app-ui://ui/js/panel/index.js');
  const { TerminalView } = await import('app-ui://ui/js/terminal.js');
  const { VirtualList } = await import('app-ui://ui/js/lib/virtual-list.js');
  const { ChatView } = await import('app-ui://ui/js/chat/view.js');
  const $ = (q) => document.querySelector(q);
  const tick = () => new Promise(resolve => requestAnimationFrame(resolve));
  const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
  const timing = a => {
    if (!a.length) return {n: 0};
    const sorted = a.slice().sort((x,y) => x-y);
    const p = q => Math.round(sorted[Math.ceil(sorted.length*q)-1]*1000)/1000;
    return {n:a.length, p50:p(.50), p95:p(.95), max:p(1), over11:a.filter(v => v>11).length};
  };
  let trial;
  const wrap = (cls, key) => {
    const fn = cls.prototype[key];
    if (!fn) throw Error('missing measurement point: '+key);
    cls.prototype[key] = function(...args) {
      const run=trial;
      if (!run) return fn.apply(this,args);
      const start=performance.now();
      try { return fn.apply(this,args); }
      finally {
        const value=performance.now()-start;
        const dst=run.scopes[`${cls.name}.${key}`] ||= {calls:0,over4:0,max:0,total:0};
        dst.total+=value; dst.calls++; if(value>4) dst.over4++; dst.max=Math.max(dst.max,value);
      }
    };
  };
  for (const [cls,key] of [[Panel,'layout'],[TerminalView,'move'],[ChatView,'renderRow'],[ChatView,'renderReady'],[ChatView,'renderLive'],[VirtualList,'reset'],[VirtualList,'layout'],[VirtualList,'mount'],[VirtualList,'measure']]) wrap(cls,key);
  function start(name) {
    if (trial) throw Error('measurement already running');
    const run=trial={name,scopes:{},frames:[],widths:[],moves:[],resize:[],flags:[],samples:[]};
    const frame=t=>{if(run!==trial)return;run.frames.push(t);run.raf=requestAnimationFrame(frame);};
    const pointer=()=>run.moves.push(performance.now());
    const resize=()=>run.resize.push(performance.now());
    const changes=new ResizeObserver(entries=>{
      for(const e of entries){
        const width=e.contentRect.width;
        if(width!==run.width){run.width=width;run.widths.push(performance.now());}
      }
    });
    const box=$(name.startsWith('left')?'#side':'#panel');
    if(box)changes.observe(box);
    addEventListener('pointermove',pointer,{capture:true,passive:true});
    addEventListener('resize',resize,{passive:true});
    run.end=()=>{cancelAnimationFrame(run.raf);changes.disconnect();removeEventListener('pointermove',pointer,true);removeEventListener('resize',resize);};
    run.raf=requestAnimationFrame(frame);
    return true;
  }
  function finish(){
    const r=trial; trial=null; r.end();
    const delta=a=>timing(a.slice(1).map((t,i)=>t-a[i]));
    const moving=r.moves.length>1?r.frames.filter(t=>t>=r.moves[0] && t<=r.moves.at(-1)):[];
    return {name:r.name,frames:delta(r.frames),dragFrames:delta(moving),moveIntervals:delta(r.moves),widthUpdates:delta(r.widths.slice(1)),windowResize:delta(r.resize),latency:timing(r.samples),scopes:r.scopes};
  }
  async function scroll(){
    const box=[...document.querySelectorAll('#main *')].find(el=>el.scrollHeight>el.clientHeight+500&&/auto|scroll/.test(getComputedStyle(el).overflowY));
    if (!box) throw Error('no transcript to scroll');
    // Start outside the 32 px follow-tail region. Slowly moving from exactly
    // zero otherwise exercises repeated snap-to-end, not history scrolling.
    box.scrollTop=box.scrollHeight; await sleep(200);
    box.scrollTop-=80; await sleep(150);
    const bottom=box.scrollTop,range=Math.min(bottom-32,5400);
    const t0=await tick(); start('scroll');
    let far=0;
    for(;;){
      const t=await tick(),f=(t-t0)/4800; if(f>=1)break;
      far=Math.max(far,bottom-box.scrollTop);
      box.scrollTop=bottom-range*(1-Math.cos(f*2*Math.PI))/2;
    }
    const result=finish(); result.range=range; result.reached=far;
    if(range<500||far<range*.85||!result.scopes['ChatView.renderRow']) throw Error('history did not advance');
    return result;
  }
  async function toggle(){
    const button=$('#sideToggle');
    if (!button || innerWidth<=760)throw Error('no sidebar');
    const original=button.getAttribute('aria-expanded');
    start('left-toggle');
    for(let n=0;n<12;n++){
      const prev=button.getAttribute('aria-expanded'); const t=performance.now();
      button.click(); await tick(); await tick();
      if(button.getAttribute('aria-expanded')===prev)throw Error('sidebar not toggled');
      trial.samples.push(performance.now()-t); await sleep(250);
    }
    if(button.getAttribute('aria-expanded')!==original)throw Error('sidebar not restored');
    return finish();
  }
  async function switchTo(index){
    const live=$('#side .agent[data-do=open]');
    const saved=[...document.querySelectorAll('#side .sess[data-do=open]')].find(e=>e.dataset.id!==live?.dataset.id);
    const button=[live,saved][index]; if(!button||button.getAttribute('aria-current')==='true')throw Error('invalid switch');
    const prev=$('#body'),start=performance.now();button.click();
    while($('#body')===prev||!$('#main .msg')){if(performance.now()-start>8000)throw Error('no first message');await tick();}
    await tick();await tick();trial.samples.push(performance.now()-start);
    return true;
  }
  function grip(side='right'){
    const el=$(side==='left'?'#sideGrip':'#grip');
    if(!el||el.getAttribute('role')!=='separator'||el.getAttribute('aria-orientation')!=='vertical')return null;
    const r=el.getBoundingClientRect();if(!r.width||!r.height)return null;
    const x=side==='left'?r.left+1:r.right-2, y=r.top+r.height/2;
    return document.elementFromPoint(x,y)===el?{x,y}:null;
  }
  window.perfProbe={start,finish,scroll,toggle,switchTo,grip};
  return true;
})()
