#!/usr/bin/env python3
"""Veyra benchmark suite v2: deterministic local scenarios, warmup + median-of-N.
Usage: python3 tools/benchmark/run.py [--binary target/release/veyra]
       [--out results.json] [--reps 7] [--warmup 2] [--note "fedora charger"]
Categories: js, dom, engine (veyra bench), memory (peak RSS per scenario).
No network beyond loopback inside `veyra bench`. Numbers are this-machine
only; compare like with like (same machine, same power condition)."""
import argparse, datetime, json, os, platform, resource, socket, statistics
import subprocess, tempfile, time, pathlib, re
ROOT = pathlib.Path(__file__).resolve().parents[2]

JS = {
 "js-arithmetic-loop": "let s=0; for(let i=0;i<1000000;i++) s+=i; s",
 "js-function-calls": "function f(x){return x*2+1} let s=0; for(let i=0;i<500000;i++) s+=f(i); s",
 "js-object-access": "const o={a:1,b:2,c:3}; let s=0; for(let i=0;i<500000;i++) s+=o.a+o.b+o.c; s",
 "js-array-map-filter": "const a=Array.from({length:10000},(_,i)=>i); a.map(x=>x*2).filter(x=>x%3===0).length",
 "js-string-concat": "let s=''; for(let i=0;i<20000;i++) s+='x'; s.length",
 "js-json-roundtrip": "const o={a:[1,2,3],b:'hello',c:{d:true}}; let n=0; for(let i=0;i<20000;i++) n+=JSON.parse(JSON.stringify(o)).a.length; n",
 "js-regex": "const r=/\\b\\w+@\\w+\\.com\\b/g; let n=0; for(let i=0;i<20000;i++) n+=('a@b.com c@d.com'.match(r)||[]).length; n",
 "js-intl-numberformat": "const f=new Intl.NumberFormat('id-ID'); let n=0; for(let i=0;i<10000;i++) n+=f.format(1234567.89+i).length; n",
 "js-intl-datetimeformat": "const f=new Intl.DateTimeFormat('id-ID',{dateStyle:'full'}); let n=0; for(let i=0;i<5000;i++) n+=f.format(1700000000000+i*86400000).length; n",
 "js-intl-collator": "const c=new Intl.Collator('id'); const w=['zebra','apel','mangga','buku','kucing']; let n=0; for(let i=0;i<5000;i++) n+=w.slice().sort(c.compare)[0].length; n",
 "js-textencoder": "const e=new TextEncoder(), d=new TextDecoder(); let n=0; for(let i=0;i<20000;i++) n+=d.decode(e.encode('halo dunia '+i)).length; n",
 "js-structuredclone": "const o={a:[1,2,3],b:'hello',c:{d:[4,5,6]}}; let n=0; for(let i=0;i<20000;i++) n+=structuredClone(o).c.d.length; n",
}
PAGES = {
 "dom-create-5000-query": """<!doctype html><html><body><div id=root></div><script>
const root=document.getElementById('root');
for(let i=0;i<5000;i++){const d=document.createElement('div');d.className='item';d.textContent='item '+i;root.appendChild(d);}
let n=0; document.querySelectorAll('.item').forEach(e=>{n+=e.textContent.length});
console.log(n);
</script></body></html>""",
 "dom-waapi-seek-gcs": """<!doctype html><html><body><div id=x style="width:10px;height:10px"></div><script>
const x=document.getElementById('x');
const an=x.animate([{opacity:0,transform:'translateX(0px)'},{opacity:1,transform:'translateX(100px)'}],{duration:1000,iterations:Infinity});
let s=0; for(let i=0;i<5000;i++){an.currentTime=i%1000; s+=getComputedStyle(x).opacity.length;}
console.log(s, document.getAnimations().length);
</script></body></html>""",
 "dom-css-animation-seek": """<!doctype html><html><head><style>
@keyframes slide{from{opacity:0;left:0px}to{opacity:1;left:100px}}
#x{position:relative;width:10px;height:10px;animation:slide 1s linear infinite}
</style></head><body><div id=x></div><script>
const x=document.getElementById('x'); const an=x.getAnimations()[0];
let s=0; for(let i=0;i<5000;i++){an.currentTime=i%1000; s+=getComputedStyle(x).opacity.length;}
console.log(s);
</script></body></html>""",
 "dom-canvas2d-fillrect": """<!doctype html><html><body><canvas id=c width=400 height=400></canvas><script>
const ctx=document.getElementById('c').getContext('2d');
for(let i=0;i<20000;i++){ctx.fillStyle=i%2?'#5b8cff':'#0d1117';ctx.fillRect(i%390,(i*7)%390,10,10);}
console.log('done');
</script></body></html>""",
 "dom-selector-has-is": """<!doctype html><html><head><style>
.card:has(> .tag){color:red} :is(.a,.b,.c) .item{font-weight:bold} .item:hover{color:blue}
</style></head><body><div id=root></div><script>
const root=document.getElementById('root');
for(let i=0;i<1000;i++){const d=document.createElement('div');d.className='card a';d.innerHTML='<span class="tag">t</span><span class="item">item '+i+'</span>';root.appendChild(d);}
let n=0; for(let i=0;i<20;i++) n+=document.querySelectorAll('.card:has(> .tag) .item').length;
console.log(n);
</script></body></html>""",
}

def timed(cmd, reps, warmup):
    for _ in range(warmup):  # discarded: page cache, allocator, governor ramp
        r=subprocess.run(cmd,capture_output=True,text=True,cwd=ROOT,timeout=300)
        if r.returncode!=0: raise RuntimeError(f"{cmd} -> {r.returncode}: {r.stderr[:300]}")
    times=[]; peak=0
    for _ in range(reps):
        t=time.perf_counter()
        r=subprocess.run(cmd,capture_output=True,text=True,cwd=ROOT,timeout=300)
        times.append((time.perf_counter()-t)*1000)
        peak=max(peak, resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss/1024)
        if r.returncode!=0: raise RuntimeError(f"{cmd} -> {r.returncode}: {r.stderr[:300]}")
    return {"median_ms":round(statistics.median(times),2),
            "mean_ms":round(statistics.mean(times),2),
            "min_ms":round(min(times),2),"max_ms":round(max(times),2),
            "stdev_ms":round(statistics.pstdev(times),2) if len(times)>1 else 0,
            "reps":reps,"warmup":warmup,"peak_rss_mb":round(peak,1)}

def engine_results(bin):
    """Parse `veyra bench`: keep the FULL scenario name (every token before
    'median' except byte counts), convert µs to ms. v1 kept only the first
    token, collapsing goto/js/res rows into indistinguishable repeats."""
    out=subprocess.run([bin,"bench"],capture_output=True,text=True,cwd=ROOT,timeout=600)
    if out.returncode!=0: raise RuntimeError(f"veyra bench -> {out.returncode}: {out.stderr[:300]}")
    rows=[]
    for line in out.stdout.splitlines():
        m=re.match(r"(.+?)\s+median\s+([\d.]+)\s+(ms|µs|us)\b",line)
        if not m: continue
        toks=[t for t in m.group(1).split() if not re.fullmatch(r"[\d.]+|bytes",t)]
        ms=float(m.group(2))/(1000 if m.group(3)!="ms" else 1)
        rows.append({"category":"engine","name":"-".join(toks),
                     "median_ms":round(ms,3),"reps":7})
    return rows

def main():
    ap=argparse.ArgumentParser(); ap.add_argument("--binary",default="target/release/veyra")
    ap.add_argument("--out",default="tools/benchmark/results.json")
    ap.add_argument("--reps",type=int,default=7); ap.add_argument("--warmup",type=int,default=2)
    ap.add_argument("--note",default="",help="power/machine condition, e.g. 'fedora charger balanced'")
    a=ap.parse_args()
    bin=str(ROOT/a.binary); results=[]
    for name,expr in JS.items():
        r=timed([bin,"js-eval",expr],a.reps,a.warmup)
        results.append({"category":"js","name":name,**r}); print(name,r["median_ms"],"ms")
    with tempfile.TemporaryDirectory() as td:
        for name,html in PAGES.items():
            p=pathlib.Path(td)/(name+".html"); p.write_text(html)
            r=timed([bin,"js",str(p)],a.reps,a.warmup)
            results.append({"category":"dom","name":name,**r}); print(name,r["median_ms"],"ms")
    eng=engine_results(bin); results+=eng
    print(f"engine scenarios: {len(eng)}")
    meta={"schema":2,"binary":a.binary,
          "binary_bytes":os.path.getsize(bin),
          "commit":subprocess.run(["git","rev-parse","--short","HEAD"],capture_output=True,text=True,cwd=ROOT).stdout.strip(),
          "date":datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
          "host":socket.gethostname(),"platform":platform.platform(),
          "cpu_count":os.cpu_count(),"note":a.note or "this-machine baseline only"}
    pathlib.Path(ROOT/a.out).write_text(json.dumps({"meta":meta,"results":results},indent=1))
    print("wrote",a.out,len(results),"scenarios")
if __name__=="__main__": main()
