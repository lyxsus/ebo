"""Mac-local reproducibility bridge. The reference assets are private research
archives, not dependencies of the Ebo programs. No policy or game-source code
is copied into this repository. Use the frozen Python prototype to construct
causal requests and compare Ebo outputs. No network calls."""
import argparse, collections, gzip, hashlib, json, os, pathlib, subprocess, sys, tempfile, time
ROOT=pathlib.Path(__file__).resolve().parent
def load(p):
    return json.load(gzip.open(p,'rt')) if str(p).endswith('.gz') else json.load(open(p))
def call(bin,file,fn,*args):
    data=json.dumps(list(args),separators=(',', ':'))
    if len(data)>100000 and len(args)==1:
        with tempfile.NamedTemporaryFile(mode='w',suffix='.json') as f:
            json.dump(args[0],f);f.flush()
            result=subprocess.run([bin,'apply',str(ROOT/file),fn,'@'+f.name],capture_output=True,text=True,timeout=180)
    else:
        result=subprocess.run([bin,'apply',str(ROOT/file),fn,data],capture_output=True,text=True,timeout=180)
    if result.returncode:raise RuntimeError(f'{file}:{fn}: {result.stderr}')
    return json.loads(result.stdout)
def observe(bin,ref,out):
    # Full recorded component graph mask/edge reconstruction; independent raster
    # from original causal frames is verified by predecessor export_graph.py.
    rows=[];n=0;graphs=0;seen=set();fail=[]
    def batch():
        nonlocal n
        if not rows:return
        result=call(bin,'world.ebo','observeBatch',rows)
        for i,r in enumerate(result):
            if r!={'raster':True,'adjacency':True}:fail.append((n+i,r))
        n+=len(rows); rows.clear()
    with gzip.open(ref/'tracking_receipts.jsonl.gz','rt') as f:
        for i,line in enumerate(f):
            z=json.loads(line);t=z['track'];colors=[None]*4096
            for node in t['nodes']:
                for k in node['mask']:
                    assert colors[k] is None;colors[k]=node['color']
            assert hashlib.sha256(bytes(colors)).hexdigest()==t['hash']
            x=dict(nodes=t['nodes'],w=64,h=64,colors=colors,adjacency=t['observed_adjacency'])
            rows.append(x)
            if len(rows)==4:batch()
            if z['game'] not in seen:
                seen.add(z['game'])
                nodes=[dict(v,uncertain=v.get('track') in t['ambiguous_new']) for v in t['nodes']]
                receipt=call(bin,'world.ebo','graphReceipt',z['game']+':'+str(z['step']),t['hash'],nodes,64,64)
                assert receipt=={'valid':True,'components':len(t['nodes']),'adjacency':len(t['observed_adjacency'])},receipt
                graphs+=1;print('RDF graph',z['game'],receipt,flush=True)
    batch()
    assert not fail,fail[:5]
    out['observation']={'frames':n,'raster_and_adjacency_matches':n,'rdf_graphs':graphs}
def acquisition(bin,ref,fref,out):
    models={};info={}
    for folder in [ref,fref]:
        for gid,a in load(folder/'acquisition.json').items():
            if not a['qualifying']:continue
            rows=a['support_receipts']
            m=call(bin,'planning.ebo','learn',rows)
            got={z['action']:(z['delta'],z['support'],z['total']) for z in m['rules']}
            expected={k:(v['delta'],v['support'],v['total_nonzero']) for k,v in a['rules'].items()}
            assert got==expected,(gid,got,expected)
            direct={(tuple(x['p']),x['action']):tuple(x['q']) for x in m['direct']}
            exp={(tuple(e['p']),e['action']):tuple(max(sorted((tuple(q),n) for q,n in e['successors']),key=lambda row:row[1])[0]) for e in a['direct']}
            assert direct==exp,(gid,len(direct),len(exp))
            models[gid]=m;info[gid]=a;print('Acquired',gid,got,flush=True)
    out['acquisition']={'games':len(models),'rules':sum(len(m['rules']) for m in models.values()),'direct_edges':sum(len(m['direct']) for m in models.values())}
    return models,info
def composition(bin,ref,fref,models,info,out):
    sys.path.insert(0,str(ref))
    import compose as C
    from base import frame,digest
    from world import scene
    from arc_agi import Arcade,OperationMode
    from arcengine import GameAction
    arcs={}
    for folder in ['arc3-active-v09-20261223','arc3-active-v09R-20261223','arc3-active-v09F-20261224']:
        root=ref.parent/folder; a=Arcade(operation_mode=OperationMode.OFFLINE,environments_dir=str(root/'games'))
        for gid in load(root/'games_selected.json'):arcs[gid]=a
    n=0;revisions=0;initial=0;strict=0;statuses=collections.Counter()
    for path in [ref/'compositions.json.gz', fref/'compositions.json.gz', ref/'challenge_results.json.gz']:
        for r in load(path):
            if r['arm']=='random':continue
            gid=r['game'];m=models[gid];i=info[gid];sig=(i['object_color'],frozenset(map(tuple,i['object_shape'])))
            w=max(x for x,y in sig[1])+1;h=max(y for x,y in sig[1])+1
            actual_model={'signature':sig,'direct':{(tuple(z['p']),z['action']):collections.Counter({tuple(q):count for q,count in z['successors']}) for z in i['direct']},
              'rules':{a:(tuple(v['delta']),v['support'],v['total_nonzero']) for a,v in i['rules'].items()}}
            e,obs=C.newenv(arcs[gid],gid);a=frame(obs);p=C.loc(scene(a)[0],sig);target=tuple(r['target']);over={};ov=[]
            steps=r['trajectory']
            for t in range(len(steps)+(1 if r['status']=='no_plan' else 0)):
                acts=C.simple(e);expected=C.plan(p,target,actual_model,acts,r['arm'],over,12-t)
                got=call(bin,'planning.ebo','plan',m,ov,list(p),list(target),acts,w,h,r['arm']=='compose',12-t)
                normalized=json.loads(json.dumps(expected))
                assert got['found']==(expected is not None) and got['path']==(normalized or []),(gid,r['goal'],t,got,expected)
                n+=1;initial+=t==0
                if expected is None:assert t==len(steps);break
                z=steps[t];assert expected[0][0]==z['action'] and list(expected[0][2])==z['pred'];assert a.tobytes().hex()==z['before']
                obs=e.step(GameAction[z['action']],data={});a=frame(obs);q=C.loc(scene(a)[0],sig);assert a.tobytes().hex()==z['after']
                if q is None:break
                revised=call(bin,'planning.ebo','revise',ov,list(p),z['action'],z['pred'],list(q))
                assert revised['contradiction']==z['contradiction'];ov=revised['overrides']
                if z['contradiction']:over[(p,z['action'])]=q;revisions+=1
                p=q
                if p==target:break
            assert (p==target)==(r['status']=='success')
            statuses[r['arm']+':'+r['status']]+=1;strict+=r['strict']
    out['composition']={'plan_queries':n,'initial_queries':initial,'verified_episode_refinements':revisions,'strict_successes':strict,'status_counts':dict(statuses)}
def main():
    ap=argparse.ArgumentParser();ap.add_argument('--ebo',required=True);ap.add_argument('--reference',required=True);ap.add_argument('--replication',required=True);ap.add_argument('--output',required=True);ap.add_argument('--part',choices=['observation','planning','all'],default='all');args=ap.parse_args()
    binary=str(pathlib.Path(args.ebo).resolve());ref=pathlib.Path(args.reference);fref=pathlib.Path(args.replication);out={}
    if args.part in ('observation','all'):observe(binary,ref,out)
    if args.part in ('planning','all'):
        models,info=acquisition(binary,ref,fref,out)
        composition(binary,ref,fref,models,info,out)
    json.dump(out,open(args.output,'w'),indent=2);print(out,flush=True)
if __name__=='__main__':main()
