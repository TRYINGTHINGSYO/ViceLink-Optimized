"""Compare four local Windows release replay executables. No remote traffic."""
import ctypes as c, subprocess, re, statistics, time, sys
from pathlib import Path
class Memory(c.Structure):
    _fields_=[('cb',c.c_uint32),('faults',c.c_uint32),('peak',c.c_size_t),('working',c.c_size_t),('rest',c.c_size_t*6)]
def sample(exe):
    t=time.perf_counter()
    p=subprocess.Popen([str(Path(exe).resolve()),'--nocapture'],stdout=subprocess.PIPE,text=True)
    out=p.communicate(timeout=30)[0]
    wall=time.perf_counter()-t
    if p.returncode or '60000 checked deliveries' not in out:raise ValueError('replay failed')
    handle=c.c_void_p(int(p._handle))
    m=Memory();m.cb=c.sizeof(m)
    if not c.windll.psapi.GetProcessMemoryInfo(handle,c.byref(m),m.cb):raise c.WinError()
    ticks=[c.c_ulonglong() for _ in range(4)]
    if not c.windll.kernel32.GetProcessTimes(handle,*[c.byref(a) for a in ticks]):raise c.WinError()
    return int(re.search(r'(\d+) ns/datagram',out)[1]),wall,(ticks[2].value+ticks[3].value)/1e7,m.peak/1048576
if __name__=='__main__':
    paths=sys.argv[1:]
    data={x:[] for x in paths}
    for i in range(104):
        for x in paths[i%len(paths):]+paths[:i%len(paths)]:
            result=sample(x)
            if i>=4:data[x].append(result)
    for x,rows in data.items():
        ns,wall,cpu,peak=zip(*rows)
        print(Path(x).name, 'median p95 p99 ns (per-run averages), CPU % of one core, peak MiB, dispatch datagrams/s',
              statistics.median(ns),sorted(ns)[94],sorted(ns)[98],round(100*sum(cpu)/sum(wall),1),
              round(max(peak),2),round(1e9/statistics.median(ns)))
