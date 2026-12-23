"""Parity of Ebo Bayesian posterior and predictive mutual-information ranking.
Frozen v0.9 generates a prior-only observable candidate panel from real local
simulator state. Ebo receives observation keys + binary labels, NOT Python
probabilities or scores. Compare to independent Python learner after fitting."""
import argparse,gzip,json,collections,pathlib,sys,math
from compare import call
def main():
    ap=argparse.ArgumentParser();ap.add_argument('--ebo',required=True);ap.add_argument('--reference',required=True);ap.add_argument('--output',required=True);ap.add_argument('--full',action='store_true');a=ap.parse_args()
    b=str(pathlib.Path(a.ebo).resolve());ref=pathlib.Path(a.reference);sys.path.insert(0,str(ref))
    import numpy as np
    from pilot import Learner,object_events
    from base import frame,graph,candidates,digest
    from arc_agi import Arcade,OperationMode
    from arcengine import GameAction
    def keys(c):
        return [dict(family=k[0],context=json.dumps(k,separators=(',',':'))) for k in (('base',),)+c[2]]
    total=collections.Counter();maxp=0.;maxig=0.;records=[]
    # Deterministic fixed alphabetical subset of six public games, two
    # physical prefix lengths. No outcome-based selection.
    for folder in [ref]:
        ids=json.load(open(folder/'games_selected.json'));seqs=collections.defaultdict(list)
        for l in gzip.open(folder/'receipts.jsonl.gz','rt'):
            z=json.loads(l)
            if z['train'] and z['arm']=='random' and z['seed']==6:seqs[z['gid']].append(z)
        arc=Arcade(operation_mode=OperationMode.OFFLINE,environments_dir=str(folder/'games'))
        for gid in ids:
            env=arc.make(gid,seed=6);assert type(env).__name__=='LocalEnvironmentWrapper';obs=env.observation_space or env.reset();f=frame(obs);prev='RESET';model=Learner();rows=[]
            for j,z in enumerate(seqs[gid]):
                if z.get('reset'):
                    obs=env.reset();f=frame(obs);assert f.tobytes().hex()==z['post'];prev='RESET';continue
                assert f.tobytes().hex()==z['before']
                cs=candidates(env.action_space,f,graph(f),prev)
                if j in (20,60):
                    # The frozen objective has same-action query support. Keep
                    # a fixed first 8 per action by existing candidate order in
                    # quick conformance mode; both implementations see exactly
                    # that panel. Full policy test uses --full.
                    if a.full:qs=cs
                    else:
                        by=collections.defaultdict(list)
                        for c in cs:by[c[0].name].append(c)
                        qs=[c for vs in by.values() for c in vs[:8]]
                    pred=[];scores=np.zeros(len(qs));by=collections.defaultdict(list)
                    for i,c in enumerate(qs):by[c[0].name].append(i);pred.append(model.pred(c)[0])
                    for ix in by.values():
                        s=model.scores([qs[i] for i in ix],'predictive')/len(qs)
                        for i,v in zip(ix,s):scores[i]=v
                    got=call(b,'probes.ebo','queryInput',{'rows':rows,'candidates':[dict(action=c[0].name,keys=keys(c)) for c in qs]})
                    pp=np.array(got['predictions'],dtype=float);gg=np.array(got['scores'],dtype=float)
                    ep=float(np.max(abs(pp-np.array(pred))));eg=float(np.max(abs(gg-scores)));maxp=max(maxp,ep);maxig=max(maxig,eg)
                    assert ep<1e-10 and eg<1e-10,(gid,j,ep,eg)
                    assert all(scores[k]>=max(scores)-1e-10 for k in got['winners']);assert got['winners']
                    total.update({'panels':1,'candidates':len(qs),'prediction_entries':pp.size});records.append(dict(game=gid,prefix=j,candidates=len(qs),prob_error=ep,ig_error=eg))
                    print(gid,j,len(qs),ep,eg,flush=True)
                p=z['xy'].get('x',-1)+64*z['xy'].get('y',0);chosen=next(c for c in cs if c[0].name==z['action'] and c[1]==p)
                obs=env.step(GameAction[z['action']],data=z['xy']);nextf=frame(obs);assert nextf.tobytes().hex()==z['after']
                y=object_events(graph(f),graph(nextf));assert y.tolist()==z['events']
                rows.append(dict(action=chosen[0].name,keys=keys(chosen),events=y.tolist()));model.update(chosen,y,digest(f))
                prev=z['action'];f=nextf
                if j>=60:break
    out=dict(total,max_probability_error=maxp,max_ig_error=maxig,mode='full' if a.full else 'fixed_subset',panels_detail=records)
    json.dump(out,open(a.output,'w'),indent=2);print(out,flush=True)
if __name__=='__main__':main()
