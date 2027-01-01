import sys,time,json
from pywhispercpp.model import Model
m=Model('m.bin',n_threads=4,print_progress=False,print_realtime=False)
qs=[]
for f in sys.argv[1:]:
    t=time.time(); w=' '.join(s.text for s in m.transcribe(f,language='auto',no_context=True,no_timestamps=True)); print('VOIX',f,round(time.time()-t,1),w,flush=True)
    w=w.split(); 
    if w: qs.append([f,' '.join(w[:16])]+([' '.join(w[:8]),' '.join(w[-8:])] if len(w)>10 else []))
json.dump(qs,open('q.json','w'))
