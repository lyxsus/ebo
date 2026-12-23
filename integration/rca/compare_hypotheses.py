"""Replay the frozen history-refinement comparison in the Ebo implementation.
The independent Python score is recomputed from source receipt partitions."""
import argparse,collections,gzip,json,pathlib
from compare import call
def annotated(seq):
    prev=prev2=preraster='RESET';since=0;vis=collections.Counter()
    for i,z in enumerate(seq):
        if z.get('reset'):prev=prev2=preraster='RESET';since=0;continue
        k=z['pre_hash'],z['action'],tuple(sorted(z['xy'].items()));ctx=(prev,(prev2,prev),preraster,i%2,since%2,vis[k]%2)
        yield k,ctx,z['post_hash']
        prev2,prev=prev,z['action'];preraster=z['pre_hash'];since+=1;vis[k]+=1
def encode(k,ctx,**fields):
    return dict(key=json.dumps(k,separators=(',',':')),contexts=[json.dumps(c,separators=(',',':')) for c in ctx],**fields)
def main():
    ap=argparse.ArgumentParser();ap.add_argument('--ebo',required=True);ap.add_argument('--reference',required=True);ap.add_argument('--output',required=True);a=ap.parse_args()
    b=str(pathlib.Path(a.ebo).resolve());root=pathlib.Path(a.reference).parent;groups=collections.defaultdict(dict)
    for folder in ['arc3-active-v09-20261223','arc3-active-v09R-20261223','arc3-active-v09F-20261224']:
        seqs=collections.defaultdict(list)
        for l in gzip.open(root/folder/'receipts.jsonl.gz','rt'):
            z=json.loads(l)
            if z['train']:seqs[z['gid'],z['seed'],z['arm']].append(z)
        for (g,s,arm),seq in seqs.items():groups[g,s][arm]=seq
    total=collections.Counter()
    for (game,seed),arms in sorted(groups.items()):
        base=collections.defaultdict(collections.Counter);context=collections.defaultdict(collections.Counter);rows=[]
        for arm in ['novelty','total','predictive']:
            for k,ctx,y in annotated(arms[arm]):
                base[k][y]+=1
                for i,c in enumerate(ctx):context[k,i,c][y]+=1
                rows.append(encode(k,ctx,outcome=y))
        queries=list(annotated(arms['random']))
        out=call(b,'hypotheses.ebo','forecastsInput',{'rows':rows,'queries':[encode(k,c) for k,c,y in queries]})
        assert len(out)==len(queries)
        for (k,ctx,y),got in zip(queries,out):
            total['held']+=1
            if k not in base:assert got==dict(known=False,alias=False,base='',refined='',support=0,feature=-1);continue
            total['repeat']+=1;ba=max(sorted(base[k]),key=base[k].get);p=ba;alias=len(base[k])>1;feature=-1;support=0
            if alias:
                total['alias_held']+=1;choices=[]
                for i,c in enumerate(ctx):
                    h=context.get((k,i,c),{})
                    if len(h)==1 and sum(h.values())>=2:choices.append((-sum(h.values()),i,next(iter(h))))
                if choices:
                    neg,feature,p=min(choices);support=-neg;total['refinement_support']+=1
            assert got==dict(known=True,alias=alias,base=ba,refined=p,support=support,feature=feature),(game,seed,got,ba,p)
            total['base_correct']+=int(ba==y);total['refined_correct']+=int(p==y)
        print(game,seed,len(queries),'passed',flush=True)
    out=dict(total,game_seed_pairs=len(groups));json.dump(out,open(a.output,'w'),indent=2);print(out,flush=True)
if __name__=='__main__':main()
