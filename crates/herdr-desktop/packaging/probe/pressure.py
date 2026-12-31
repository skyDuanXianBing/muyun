#!/usr/bin/env python3
"""15 real PTYs in one isolated daemon. Only synthetic data enters the window."""
import math
import re
import statistics
import subprocess
from runtime import Runtime, Path, contextlib, tempfile, time, sys, wait_until


def processes():
    # No command arguments or terminal buffers are captured. WebKit services
    # are launched by launchd; check the new PID set again after the window exits.
    rows={}
    for line in subprocess.check_output(['/bin/ps','-axo','pid=,ppid=,rss=,comm='],text=True).splitlines():
        parts=line.split(None,3)
        if len(parts)==4:
            pid,ppid,rss,cmd=parts
            rows[int(pid)]=(int(ppid),int(rss),'com.apple.WebKit.' in cmd)
    return rows


def tree(rows,pid):
    owned={pid}
    while True:
        new={p for p,(ppid,_,_) in rows.items() if ppid in owned}-owned
        if not new:
            return owned
        owned.update(new)


def sample(rows,selected):
    return sum(rows[p][1] for p in selected if p in rows)/1024


def main(bundle,target):
    with tempfile.TemporaryDirectory(prefix="my-",dir="/var/tmp") as tmp,contextlib.ExitStack() as cleanup:
        r=Runtime(Path(tmp).resolve(),bundle,target,cleanup)
        r.start()
        r.populate(15)
        def active():
            return {p:p.stat().st_mtime_ns for p in r.root.glob('size-*')}
        wait_until(lambda:len(active())==15,'not all foreground processes started')
        before=active()
        old=processes()
        r.window(stats=True)
        r.step('a','attached')
        r.step('f','front')
        time.sleep(1)
        start=time.monotonic()
        inputs=[]
        samples=[]
        for i in range(100):
            inputs.append(int(r.step('i')))
            if i in (20,50,80):
                samples.append(processes())
            time.sleep(.05)
        duration=time.monotonic()-start
        received=[int(t) for t in (r.root/'echo').read_text().splitlines()]
        assert len(received)==len(inputs), 'dropped or duplicate key'
        delta=sorted((b-a)/1e6 for a,b in zip(inputs,received))
        assert min(delta)>0
        after=active()
        assert all(after[p]>before[p] for p in before)
        print(f'15 active, {duration:.2f}s, {len(inputs)} commits to PTY p50={statistics.median(delta):.3f}ms '
              f'p95={delta[math.ceil(.95*len(delta))-1]:.3f}ms')
        r.step('q')
        out=r.app.stderr.read().decode(errors='replace')
        intervals=re.search(r'desktop intervals: count=(\d+) p50_us=(\d+) p95_us=(\d+)',out)
        assert intervals and int(intervals[1])>30,'not enough on-screen draws'
        print(f'AppKit draw start intervals n={intervals[1]} p50={int(intervals[2])/1000:.3f}ms '
              f'p95={int(intervals[3])/1000:.3f}ms')
        r.assert_alive()
        web=set.intersection(*[{p for p in s if p not in old and s[p][2]} for s in samples])
        time.sleep(.9)
        web-=processes().keys()
        assert web, 'could not attribute WebKit services'
        app=[];server=[]
        for s in samples:
            app.append(sample(s,tree(s,r.app.pid)|web))
            server.append(sample(s,tree(s,r.server.pid)))
        print(f'RSS mean MiB: desktop/controller/reader + {len(web)} new transient WebKit={statistics.mean(app):.2f} '
              f'server+PTY processes={statistics.mean(server):.2f} combined={statistics.mean(app)+statistics.mean(server):.2f}')


if __name__=='__main__':
    main(Path(sys.argv[1]), Path(sys.argv[2]))
