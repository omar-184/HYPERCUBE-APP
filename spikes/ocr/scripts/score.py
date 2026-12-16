# Spike script: scores OCR output in out/*.md against the generated pages (numbers, words, tables).
import re, glob, json, os
from html.parser import HTMLParser
class T(HTMLParser):
    def __init__(s): super().__init__(); s.t=[]
    def handle_data(s,d): s.t.append(d)
def gt_text(n):
    p=T(); p.feed(open(f'/tmp/spike/gen/gen-{n}.html').read()); return ' '.join(p.t[1:])  # skip style
NUMS={'lab':['13.8','5.3','0.6','104','250','13.0','17.0','3.5','5.1','0.7','1.3','70','99','150','400','HC-0042'],
      'mixed':['3.14','2026-12-16','1,250.75','12','AB-17/x']}
HAR=re.compile('[ً-ْـ]')
def norm(s): return HAR.sub('',s).replace('ی','ي').replace('ک','ك')
def words(s): return [w for w in re.findall(r'[؀-ۿA-Za-z]{2,}',norm(s))]
def numtoks(s): return [t.lstrip('-') for t in re.findall(r'(?<![\d.,/])[A-Za-z]*-?\d[\d.,/x\-]*\d|(?<![\d.])\d(?![\d.])|[A-Z]{2}-\d+|AB-17/x',s)]
rows=[]
for f in sorted(glob.glob('out/*.md')):
    b=os.path.basename(f)[:-3]; page,eng=b.rsplit('.',1); doc,cond=page.split('__')
    out=open(f).read(); gt=gt_text({'lab-en':'lab-en','lab-ar':'lab-ar','mixed':'mixed-en-ar'}[doc])
    exp=NUMS['lab' if doc.startswith('lab') else 'mixed']
    got=numtoks(out.replace('‎','').replace('‏',''))
    # count expected numbers present as whole tokens (multiset)
    pool=list(got); hit=0
    for e in exp:
        if e in pool: pool.remove(e); hit+=1
    gw=words(gt); ow=set(words(out)); wr=sum(w in ow for w in gw)/len(gw)
    t,m=open(f'out/{page}.{eng}.time').read().split()
    tbl='|---' in out
    rows.append(dict(doc=doc,cond=cond,engine=eng,num_ok=hit,num_total=len(exp),word_recall=round(wr,3),seconds=float(t),peak_mb=round(int(m)/1024),table=tbl))
json.dump(rows,open('ocr-results.json','w'),indent=0)
for r in rows: print(f"{r['doc']:7s} {r['cond']:7s} {r['engine']:10s} nums {r['num_ok']:2d}/{r['num_total']}  words {r['word_recall']:.2f}  {r['seconds']:5.2f}s {r['peak_mb']:4d}MB table={r['table']}")
