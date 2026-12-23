"""Local ARC3 adapter for the bounded Ebo core. Ebo owns decisions. Python
serializes public SDK observations (segmentation/context keys retained here)
and carries episode receipts. Never reads game sources or hidden state.
Needs original research archives and official toolkit, no network."""
import argparse,collections,gzip,json,pathlib,sys,random
from compare import call,load
def main():
    ap=argparse.ArgumentParser();ap.add_argument('--ebo',required=True);ap.add_argument('--world-reference',required=True);ap.add_argument('--probe-reference',required=True);ap.add_argument('--output',required=True);args=ap.parse_args()
    b=str(pathlib.Path(args.ebo).resolve());wref=pathlib.Path(args.world_reference);pref=pathlib.Path(args.probe_reference)
    sys.path.insert(0,str(wref))
    from world import scene
    from base import frame,digest,graph,candidates
    import numpy as np
    from arc_agi import Arcade,OperationMode
    from arcengine import GameAction,GameState
    arcs={}
    for folder in ['arc3-active-v09-20261223','arc3-active-v09R-20261223','arc3-active-v09F-20261224']:
        root=wref.parent/folder;arc=Arcade(operation_mode=OperationMode.OFFLINE,environments_dir=str(root/'games'));arcs.update({g:arc for g in load(root/'games_selected.json')})
    def new(gid,seed):
        e=arcs[gid].make(gid,seed=seed);assert type(e).__name__=='LocalEnvironmentWrapper';return e,e.observation_space or e.reset()
    def nodes(a):
        return [dict(local=i,color=o.color,mask=list(o.mask),bbox=list(o.box),context=o.background,track=None) for i,o in enumerate(scene(a)[0])]
    def locate(a,info):
        ns=nodes(a);shape=sorted(x+64*y for x,y in info['object_shape'])
        r=call(b,'world.ebo','locate',ns,info['object_color'],shape);return tuple(r['p']) if r['known'] else None
    aq=load(wref/'challenge_acquisition.json');goals=load(wref/'challenge_goals.json.gz');models={g:call(b,'planning.ebo','learn',i['support_receipts']) for g,i in aq.items()}
    receipts=[];wins=collections.Counter()
    for g in goals:
        if g['status']!='eligible':continue
        gid=g['game'];info=aq[gid];e,obs=new(gid,6);a=frame(obs);p=locate(a,info);assert p==tuple(info['initial']);target=tuple(g['target']);ov=[]
        w=max(x for x,y in info['object_shape'])+1;h=max(y for x,y in info['object_shape'])+1
        status='budget';trace=[]
        for t in range(12):
            if p==target:status='success';break
            acts=sorted(a.name for a in e.action_space if not a.is_complex() and a.name!='RESET')
            if obs.state in (GameState.WIN,GameState.GAME_OVER) or not acts:status='terminal';break
            plan=call(b,'planning.ebo','plan',models[gid],ov,list(p),list(target),acts,w,h,True,12-t)
            if not plan['found'] or not plan['path']:status='no_plan';break
            act,_,prediction,inferred=plan['path'][0]
            obs=e.step(GameAction[act],data={});z=frame(obs);q=locate(z,info)
            if q is not None:
                revision=call(b,'planning.ebo','revise',ov,list(p),act,prediction,list(q));ov=revision['overrides']
            else:revision=None
            trace.append(dict(action=act,p=p,prediction=prediction,q=q,inferred=inferred,pre=digest(a),post=digest(z),revision=revision))
            if q is None:status='ambiguous';break
            p=q;a=z
            if p==target:status='success';break
        wins[status]+=1;receipts.append(dict(game=gid,goal=g['goal_index'],target=target,status=status,trace=trace))
    expected=load(wref/'challenge_results.json.gz');expected={(x['game'],x['goal']):x for x in expected if x['arm']=='compose'}
    assert len(receipts)==len(expected)
    for r in receipts:
        x=expected[r['game'],r['goal']];assert r['status']==x['status'] and [v['action'] for v in r['trace']]==[v['action'] for v in x['trajectory']],(r,x['status'])
    print('Native Ebo selected, executed challenge',dict(wins),flush=True)
    # Native Ebo selects real world probes. The official SDK's Python adapter
    # extracts visible component graph/features and actual binary effect labels.
    sys.path.remove(str(wref));sys.path.insert(0,str(pref))
    from pilot import object_events
    probes=[]
    gids=load(pref/'games_selected.json')[:2]
    for gid in gids:
        e,obs=new(gid,8);f=frame(obs);prev='RESET';rng=random.Random(12353);rows=[];vis=collections.Counter();exact=collections.Counter()
        for t in range(20):
            if obs.state in (GameState.WIN,GameState.GAME_OVER):break
            g=graph(f);cs=candidates(e.action_space,f,g,prev)
            def keys(c):return [dict(family=k[0],context=json.dumps(k,separators=(',',':'))) for k in (('base',),)+c[2]]
            h=digest(f)
            req=dict(rows=rows,candidates=[dict(action=c[0].name,keys=keys(c),visits=vis[c[3]],exact=exact[h,c[0].name,c[1]],tie=int(rng.random()*2**53)) for c in cs])
            chosen=call(b,'probes.ebo','choose',req);idx=chosen['index'];c=cs[idx];act,p,ks,nov=c
            data={'x':p%64,'y':p//64} if p>=0 else {}
            obs=e.step(act,data=data);z=frame(obs);y=object_events(g,graph(z))
            rows.append(dict(action=act.name,keys=keys(c),events=y.tolist()));vis[nov]+=1;exact[h,act.name,p]+=1
            probes.append(dict(game=gid,t=t,action=act.name,xy=data,pre=h,post=digest(z),index=idx,score=chosen['score'],prediction=chosen['prediction'],events=y.tolist()))
            prev=act.name;f=z
        print('Native Ebo selected actual probes',gid,len(rows),flush=True)
    out=dict(challenge_tasks=len(receipts),native_challenge_status=dict(wins),matching_reference_actions=len(receipts),native_probe_commands=len(probes),probe_games=gids,challenge_receipts=receipts,probe_receipts=probes)
    json.dump(out,open(args.output,'w'),indent=2);print({k:v for k,v in out.items() if not k.endswith('receipts')},flush=True)
if __name__=='__main__':main()
