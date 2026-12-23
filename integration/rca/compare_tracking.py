"""Compare Ebo identity association to the frozen Python tracker on chronological
real episodes. Pixel segmentation remains the adapter; Ebo owns assignment.
Uses selected initial chronological prefixes and explicit ambiguity/birth/death
cases from earlier receipts. No official game result or true identity claim."""
import argparse, collections, gzip, json, pathlib, sys
from compare import call
def main():
    ap=argparse.ArgumentParser();ap.add_argument('--ebo',required=True);ap.add_argument('--reference',required=True);ap.add_argument('--output',required=True);ap.add_argument('--prefix',type=int,default=10);a=ap.parse_args()
    b=str(pathlib.Path(a.ebo).resolve());ref=pathlib.Path(a.reference);sys.path.insert(0,str(ref))
    import numpy as np
    from world import scene
    def raw_nodes(hexframe):
        x=np.frombuffer(bytes.fromhex(hexframe),dtype=np.uint8).reshape(64,64)
        return [dict(local=i,color=o.color,mask=list(o.mask),bbox=list(o.box),context=o.background) for i,o in enumerate(scene(x)[0])]
    def clean(nodes):
        return [{k:n[k] for k in ('local','color','mask','bbox','context')} for n in nodes]
    prior_frames={}
    for p in ['arc3-active-v09-20261223','arc3-active-v09R-20261223']:
        for line in gzip.open(ref.parent/p/'receipts.jsonl.gz','rt'):
            z=json.loads(line)
            if z['arm']=='random' and z['seed']==6 and z['train'] and not z.get('reset'):prior_frames[z['gid'],z['t']]=z['before']
    groups=collections.defaultdict(list)
    for line in gzip.open(ref/'tracking_receipts.jsonl.gz','rt'):
        z=json.loads(line);groups[z['game'],z['episode']].append(z)
    stats=collections.Counter();details=[]
    def check(state,z):
        tr=z['track'];actual=call(b,'tracking.ebo','stepInput',{'state':state,'nodes':clean(tr['nodes'])})
        expected={n['local']:n['track'] for n in tr['nodes'] if n['track'] is not None}
        got={n['local']:n['id'] for n in actual['state']['ids']}
        assert expected==got,(z['game'],z['step'],'identity',len(expected),len(got),[(k,expected.get(k),got.get(k)) for k in set(expected)|set(got) if expected.get(k)!=got.get(k)][:5])
        assert sorted(actual['births'])==sorted(tr['births']) and sorted(actual['deaths'])==sorted(tr['deaths']),(z['game'],z['step'],'birth/death')
        assert sorted(actual['ambiguousNew'])==sorted(tr['ambiguous_new']) and sorted(actual['ambiguousOld'])==sorted(n['id'] for n in tr['ambiguous_old']),(z['game'],z['step'],'ambiguous')
        assert actual['linked']==tr['linked'];stats.update({'frames':1,'links':tr['linked'],'births':len(tr['births']),'deaths':len(tr['deaths']),'ambiguity':len(tr['ambiguous_new'])})
        return actual['state']
    for (gid,ep),seq in sorted(groups.items()):
        first=seq[0];state=call(b,'tracking.ebo','initial',raw_nodes(prior_frames[gid,first['step']]))
        for z in seq[:a.prefix]:state=check(state,z)
        print(gid,ep,min(a.prefix,len(seq)),'passed',flush=True)
    # Check one actual frame per kind of special event not in prefix, using
    # trace-derived prior state and prior velocity; avoids hidden future info.
    targets={'ambiguous':lambda r:bool(r['track']['ambiguous_new']),'births':lambda r:bool(r['track']['births']),'deaths':lambda r:bool(r['track']['deaths'])}
    for label,pred in targets.items():
        found=False
        for (gid,ep),seq in sorted(groups.items()):
            velocity={};highest=-1
            for i,z in enumerate(seq):
                prev=seq[i-1] if i else None
                if i>=a.prefix and prev and pred(z):
                    nodes=clean(prev['track']['nodes'])
                    # Ebo initial constructs canonical shapes; override ids with
                    # frozen prior observation identities, not current assignments.
                    state=call(b,'tracking.ebo','initial',nodes)
                    state['ids']=[dict(local=n['local'],id=n['track'],velocity=velocity.get(n['track'],[0,0])) for n in prev['track']['nodes'] if n['track'] is not None]
                    state['next']=highest+1
                    check(state,z);details.append((label,gid,z['step']));found=True;break
                for n in z['track']['nodes']:
                    if n['track'] is not None:highest=max(highest,n['track'])
                for change in z['track']['changes']:velocity[change['id']]=[change['dx'],change['dy']]
            if found:break
    result={'chronological_prefix_each_episode':a.prefix,'checked_events':details,'totals':dict(stats)};json.dump(result,open(a.output,'w'),indent=2);print(result,flush=True)
if __name__=='__main__':main()
