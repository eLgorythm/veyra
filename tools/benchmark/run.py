#!/usr/bin/env python3
"""Veyra benchmark suite v1: deterministic local scenarios, median-of-N.
Usage: python3 tools/benchmark/run.py [--binary target/release/veyra] [--out results.json]
Categories: js, dom, engine (veyra bench), memory. No network beyond loopback
inside `veyra bench`. Numbers are this-machine only; compare like with like."""
import argparse, json, resource, statistics, subprocess, time, pathlib, re, sys
ROOT = pathlib.Path(__file__).resolve().parents[2]

JS = {
 "js-arithmetic-loop": "let s=0; for(let i=0;i<1000000;i++) s+=i; s",
 "js-function-calls": "function f(x){return x*2+1} let s=0; for(let i=0;i<500000;i++) s+=f(i); s",
 "js-object-access": "const o={a:1,b:2,c:3}; let s=0; for(let i=0;i<500000;i++) s+=o.a+o.b+o.c; s",
 "js-array-map-filter": "const a=Array.from({length:10000},(_,i)=>i); a.map(x=>x*2).filter(x=>x%3===0).length",
 "js-string-concat": "let s=''; for(let i=0;i<20000;i++) s+='x'; s.length",
 "js-json-roundtrip": "const o={a:[1,2,3],b:'hello',c:{d:true}}; let n=0; for(let i=0;i<20000;i++) n+=JSON.parse(JSON.stringify(o)).a.length; n",
 "js-regex": "const r=/\\b\\w+@\\w+\\.com\\b/g; let n=0; for(let i=0;i<20000;i++) n+=('a@b.com c@d.com'.match(r)||[]).length; n",
}
DOM_HTML = """<!doctype html><html><body><div id=root></div><script>
const root=document.getElementById('root');
for(let i=0;i<5000;i++){const d=document.createElement('div');d.className='item';d.textContent='item '+i;root.appendChild(d);}
let n=0; document.querySelectorAll('.item').forEach(e=>{n+=e.textContent.length});
console.log(n);
</script></body></html>"""

def timed(cmd, reps=5):
    times=[]; peak=0
    for _ in range(reps):
        t=time.perf_counter()
        r=subprocess.run(cmd,capture_output=True,text=True,cwd=ROOT,timeout=300)
        times.append((time.perf_counter()-t)*1000)
        peak=max(peak, resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss/1024)
        if r.returncode!=0: raise RuntimeError(f"{cmd} -> {r.returncode}: {r.stderr[:300]}")
    return {"median_ms":round(statistics.median(times),2),"mean_ms":round(statistics.mean(times),2),
            "min_ms":round(min(times),2),"reps":reps,"peak_rss_mb":round(peak,1)}

def main():
    ap=argparse.ArgumentParser(); ap.add_argument("--binary",default="target/release/veyra")
    ap.add_argument("--out",default="tools/benchmark/results.json"); a=ap.parse_args()
    bin=str(ROOT/a.binary); results=[]
    for name,expr in JS.items():
        r=timed([bin,"js-eval",expr]); results.append({"category":"js","name":name,**r}); print(name,r["median_ms"],"ms")
    dom=ROOT/"tools/benchmark/dom-fixture.html"; dom.write_text(DOM_HTML)
    r=timed([bin,"js",str(dom)]); results.append({"category":"dom","name":"dom-create-5000-query",**r}); print("dom",r["median_ms"],"ms")
    out=subprocess.run([bin,"bench"],capture_output=True,text=True,cwd=ROOT,timeout=600)
    for line in out.stdout.splitlines():
        m=re.match(r"(\S+)\s+.*?median\s+([\d.]+) ms",line)
        if m: results.append({"category":"engine","name":m.group(1),"median_ms":float(m.group(2)),"reps":7})
    print(f"engine scenarios: {sum(1 for r in results if r['category']=='engine')}")
    meta={"binary":a.binary,"commit":subprocess.run(["git","rev-parse","--short","HEAD"],capture_output=True,text=True,cwd=ROOT).stdout.strip(),
          "note":"sandbox 1.5 CPU; this-machine baseline only"}
    pathlib.Path(ROOT/a.out).write_text(json.dumps({"meta":meta,"results":results},indent=1))
    print("wrote",a.out,len(results),"scenarios")
if __name__=="__main__": main()
