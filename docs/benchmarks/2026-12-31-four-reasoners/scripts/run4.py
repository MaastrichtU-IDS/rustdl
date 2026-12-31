#!/usr/bin/env python3
"""run4.py CAP MEMKB META OUT ERR cmd...: run cmd in its own session; after CAP s kill the whole group.
META gets one JSON line: rc (124 = cap), wall, user, sys, rss_kb (largest single process)."""
import json, os, resource, signal, subprocess, sys, time
cap, mem, meta, out, err, cmd = float(sys.argv[1]), int(sys.argv[2]), *sys.argv[3:6], sys.argv[6:]
def pre():
    os.setsid()
    if mem: resource.setrlimit(resource.RLIMIT_AS, (mem*1024, mem*1024))
t = time.monotonic()
with open(out, 'wb') as o, open(err, 'wb') as e:
    p = subprocess.Popen(cmd, stdout=o, stderr=e, preexec_fn=pre)
    try: rc = p.wait(cap)
    except subprocess.TimeoutExpired: rc = 124
    wall = time.monotonic()-t
    try: os.killpg(p.pid, signal.SIGKILL)
    except ProcessLookupError: pass
    p.wait()
r = resource.getrusage(resource.RUSAGE_CHILDREN)
json.dump(dict(rc=rc, wall=round(wall,3), user=round(r.ru_utime,3), sys=round(r.ru_stime,3), rss_kb=r.ru_maxrss), open(meta, 'w'))
sys.exit(rc if rc >= 0 else 128-rc)
