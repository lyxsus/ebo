"""Run public smoke against the Ebo native controller and compare independent exact values."""
from itertools import product
from fractions import Fraction as F
from collections import defaultdict
from functools import lru_cache
import argparse, json, subprocess

p=argparse.ArgumentParser()
p.add_argument('--ebo',required=True)
p.add_argument('--engine',required=True)
p.add_argument('--out',required=True)
args=p.parse_args()
records=[]
def run(task,hist):
    q=subprocess.run([args.ebo,'apply',args.engine,'investigate',json.dumps([task,hist],separators=(',',':'))],capture_output=True,text=True)
    if q.returncode:
        raise RuntimeError(q.stderr or q.stdout)
    return json.loads(q.stdout)

def panel(kind,target,ordering):
    worlds=tuple(product(range(2),range(2),range(4 if kind=='single' else 2)))
    specs={'Inspect':(4,(),lambda g,p,n:p)}
    if kind=='single':
        specs.update(Read=(4,('Inspect',),lambda g,p,n:g),
                     Preview=(10,(),lambda g,p,n:g^(n==0)))
    else:
        specs.update(ReadA=(4,('Inspect',),lambda g,p,n:g if p==0 else n),
                     ReadB=(4,('Inspect',),lambda g,p,n:n if p==0 else g))
    names=list(specs)
    if ordering=='reverse': names=names[::-1]
    ids={name:f'opaque-{(i+2)*37+19}' for i,name in enumerate(names)}
    label=lambda w:w[target]
    act=[{'id':ids[a],'cost':specs[a][0],'requires':[names.index(b) for b in specs[a][1]]} for a in names]
    hypotheses=[{'id':f'w-{i}','tier':0,'answer':str(label(w)),'predictions':[str(int(specs[a][2](*w))) for a in names]} for i,w in enumerate(worlds)]

    @lru_cache(None)
    def oracle(belief,used,remaining):
        labels=[label(w) for w in belief]
        scores={'STOP':F(min(labels.count(0),labels.count(1)),len(labels))}
        if remaining:
            for a in names:
                cost,req,out=specs[a]
                if a in used or not set(req)<=set(used):continue
                groups=defaultdict(list)
                for w in belief:groups[out(*w)].append(w)
                scores[a]=F(cost,100)+sum(F(len(ws),len(belief))*oracle(tuple(ws),tuple(sorted((*used,a))),remaining-1)[0] for ws in groups.values())
        v=min(scores.values())
        return v,tuple(a for a in scores if scores[a]==v)

    for max_actions in (0,1,2,3):
        scope=f'{kind}-{target}-{ordering}-{max_actions}'
        task={'scope':scope,'revision':42,'budget':100,'maxActions':max_actions,'allowRisk':True,'actions':act,'hypotheses':hypotheses}
        totals=[]
        for wi,w in enumerate(worlds):
            hist=[]; belief=worlds; used=(); steps=[]; paid=0
            while True:
                got=run(task,hist)
                val,best=oracle(belief,used,max_actions-len(hist))
                nv=F(got['expectedLossNumerator'],got['expectedLossDenominator'])
                assert nv==val,(scope,wi,hist,nv,val,got)
                assert got['spent']==paid,(scope,wi,hist,got)
                legal={ids[a] for a in names if max_actions>len(hist) and a not in used
                       and set(specs[a][1])<=set(used) and specs[a][0]<=100-paid}
                assert set(got['legal'])==legal,(scope,wi,hist,got)

                assert set(got['compatible'])=={f'w-{worlds.index(x)}' for x in belief},(scope,wi,hist,got)
                if got['status']!='experiment':
                    assert 'STOP' in best,(scope,wi,hist,best,got)
                    answer=int(got['answer']); labels=[label(x) for x in belief]
                    assert labels.count(answer)==max(labels.count(0),labels.count(1))
                    totals.append(F(paid,100)+int(answer!=label(w)))
                    break
                a=names[got['actionIndex']]
                assert a in best and 'STOP' not in best,(scope,wi,hist,best,got)
                cost,req,out=specs[a]; assert got['actionId']==ids[a] and got['cost']==cost
                value=str(int(out(*w)))
                hist.append({'id':f'r-{len(hist)}','scope':scope,'revision':42+len(hist),'index':names.index(a),'actionId':ids[a],'value':value,'kind':'observation'})
                belief=tuple(x for x in belief if str(int(out(*x)))==value)
                used=tuple(sorted((*used,a)));paid+=cost
                steps.append([a,value])
            records.append({'scope':scope,'world':w,'steps':steps,'decision':answer,'loss':str(totals[-1])})
        average=sum(totals)/len(totals)
        assert average==oracle(worlds,(),max_actions)[0],(scope,average)
        print(scope, len(worlds),'value',str(average),flush=True)
for ordering in ('normal','reverse'):
    panel('single',0,ordering)
    panel('single',1,ordering)
    panel('adaptive',0,ordering)
with open(args.out,'w') as out:json.dump(records,out,indent=2)
print('Exact independent trace comparisons:',len(records),flush=True)
