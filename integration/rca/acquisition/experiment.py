#!/usr/bin/env python3
"""Frozen fixture host and independent scorer. All graph reasoning, candidates,
ranking, training, decision, and generated Ebo source are native Ebo. Python
only creates synthetic observations, reads public ARC inputs, splits receipts,
dispatches CLI calls and scores hidden outcomes after decisions freeze.
"""
import argparse, collections, copy, hashlib, json, pathlib, random, shutil, subprocess, tempfile, time
HERE=pathlib.Path(__file__).resolve().parent
REPO=HERE.parents[2]
ARC_ROOT=pathlib.Path.home()/'devel/lyxsus/arc-agi-3/data'
OLD_ARC={'arc-1':['25d8a9c8','6e02f1e3','794b24be','a3df8b1e'],'arc-2':['1c0d0a4b','332efdb3','2a28add5','5ad8a7c0']}
SEED=20261224
BUDGET=2
STEPS=40
ONLINE_STEPS=4

def canon(x): return json.dumps(x,sort_keys=True,separators=(',',':'))
def sha(x): return hashlib.sha256(x).hexdigest()
def dump(path,x):path.write_text(json.dumps(x,indent=2,sort_keys=True)+'\n')
def fsig(row):return canon({k:v for k,v in row.items() if k!='id'})
def cli(ebo,mod,fun,*xs,expect_error=False):
    arg=canon(xs)
    if len(arg)<100000:
        p=subprocess.run([str(ebo),'apply',str(mod),fun,arg],text=True,capture_output=True,timeout=120)
    else:
        with tempfile.NamedTemporaryFile('w',suffix='.json') as f:
            f.write(canon(xs[0] if len(xs)==1 else xs));f.flush()
            name=fun if len(xs)==1 else fun+'Input'
            p=subprocess.run([str(ebo),'apply',str(mod),name,'@'+f.name],text=True,capture_output=True,timeout=120)
    if expect_error:
        assert p.returncode!=0,(fun,p.stdout,p.stderr)
        return p.stderr.strip()
    if p.returncode:raise RuntimeError((fun,p.stderr))
    return json.loads(p.stdout)

def atom(row,op,k):
    e={(x['a'],x['b']) for x in row['edges'] if x['kind']==k}
    a={x['i']:x['value'] for x in row['attrs'] if x['kind']==k}
    u,v=row['u'],row['v']
    if op=='direct':return (u,v) in e
    if op=='reverse':return (v,u) in e
    if op=='path2':return any((u,i) in e and (i,v) in e for i in range(row['size']))
    if op=='shared':return bool({j for i,j in e if i==u}&{j for i,j in e if i==v})
    if op=='equal':return u in a and v in a and a[u]==a[v]
    raise ValueError(op)
def predicate(row,expr):
    a=atom(row,expr['left']['op'],expr['left']['key']);b=atom(row,expr['right']['op'],expr['right']['key'])
    return int({'id':a,'not':not a,'and':a and b,'or':a or b,'xor':a!=b}[expr['op']])
def expr(op,a,b=None):
    return dict(op=op,left=dict(op=a[0],key=a[1]),right=dict(op=(b or a)[0],key=(b or a)[1]))

def raw(rng,scope,i,keys):
    nodes=list(range(7));rng.shuffle(nodes)
    E=[]
    for k in keys[:2]:
        d,r,p,s=[rng.randrange(2) for _ in range(4)]
        pairs=[(0,1) if d else (2,3),(1,0) if r else (3,2),
               (0,4),(4,1) if p else (4,3),(0,5),(1,5) if s else (1,3)]
        E.extend(dict(kind=k,a=nodes[a],b=nodes[b]) for a,b in pairs)
    c=rng.randrange(4);d=rng.randrange(4)
    A=[dict(kind=keys[2],i=nodes[0],value=c),dict(kind=keys[2],i=nodes[1],value=d)]
    # Unrelated node attribute differs across observations, not across label.
    A.append(dict(kind=keys[2],i=nodes[6],value=rng.randrange(1000)))
    return dict(id=f'{scope}_{i}',size=7,u=nodes[0],v=nodes[1],edges=E,attrs=A)

def synth_case(rng,scope,keys,rule,support_n=8,verify_n=12,test_n=24):
    # All phases generated independently; ensure informative labeled support
    # and verification by conditioning non-constancy (synthetic qualification).
    n=0;seen=set()
    def phase(m,mixed=True):
        nonlocal n
        while True:
            out=[]
            while len(out)<m:
                row=raw(rng,scope,n,keys);n+=1;k=fsig(row)
                if k in seen:continue
                seen.add(k);out.append(dict(row=row,label=predicate(row,rule)))
            if not mixed or len({x['label'] for x in out})>1:return out
    return dict(scope=scope,kind='synthetic',rule=rule,support=phase(support_n),
                verification=phase(verify_n),test=phase(test_n,False))

def synthetic():
    rng=random.Random(SEED);source=[];target=[]
    training=[('id','direct',0,None,0),('id','path2',0,None,0),('id','shared',1,None,0),
              ('id','reverse',1,None,0),('id','equal',2,None,0),('not','direct',1,None,0),
              ('and','direct',0,'path2',0),('or','direct',1,'shared',1),
              ('and','path2',1,'equal',2),('or','reverse',0,'equal',2),
              ('xor','reverse',0,'shared',1),('or','path2',0,'direct',1)]
    held=[('and','reverse',1,'shared',0),('xor','path2',1,'equal',2),
          ('or','direct',0,'equal',2),('id','shared',0,None,0),
          ('not','path2',1,None,0),('xor','direct',0,'reverse',0),
          ('and','path2',0,'path2',1),('or','shared',1,'reverse',0),
          ('xor','shared',0,'path2',1),('id','equal',2,None,0)]
    for name,specs,out in [('source',training,source),('held',held,target)]:
        for i,(op,x,k,y,l) in enumerate(specs):
            keys=[f'{name}{i}alpha',f'{name}{i}beta',f'{name}{i}attr']
            rule=expr(op,(x,keys[k]),(y,keys[l]) if y else None)
            out.append(synth_case(rng,f'{name}{i}',keys,rule))
    return source,target

def flat(g):return [x for r in g for x in r]
def shape(g):return len(g),len(g[0])
def eligible_arc(d):
    tr=d['train'];te=d['test']
    return len(tr)>=2 and all(shape(a['input'])==shape(a['output']) for a in tr) and len({v for a in tr for v in flat(a['output'])})==2 and sum(len(flat(a['input'])) for a in tr+te)<=250

def arc_selection():
    # Freeze previous diagnostic cohort plus first two new demo-qualified
    # training tasks per family; never evaluate test output during selection.
    result=[]
    seen_arc1={p.stem for p in (ARC_ROOT/'arc-agi-1/training').glob('*.json')}
    for fam,old in OLD_ARC.items():
        root=ARC_ROOT/f'arc-agi-{fam[-1]}'/'training'
        if not root.exists():continue
        result.extend((fam,k,'legacy') for k in old if (root/(k+'.json')).exists())
        new=[]
        for p in sorted(root.glob('*.json')):
            if p.stem in old or (fam=='arc-2' and p.stem in seen_arc1):continue
            d=json.loads(p.read_text())
            d={'train':d['train'],'test':[{'input':a['input']} for a in d['test']]}
            if eligible_arc(d):new.append(p.stem)
            if len(new)==2:break
        result.extend((fam,k,'new') for k in new)
    return result

def split_arc(rows,salt):
    groups=collections.defaultdict(list)
    for x in rows:groups[fsig(x['row'])].append(x)
    ordered=sorted(groups,key=lambda k:sha((salt+k).encode()))
    # Assign groups rather than cells; preserve contradictory labels in one
    # phase. Split only demonstration data, then cap each phase at 64 records.
    s=[];v=[]
    for i,k in enumerate(ordered):
        target=s if i%2==0 else v
        by_label={}
        for x in groups[k]:by_label.setdefault(x['label'],x)
        if len(target)+len(by_label)<=64:target.extend(by_label.values())
    return s,v

def arc_panel(ebo,selection):
    out=[]
    for fam,k,cohort in selection:
        path=ARC_ROOT/f'arc-agi-{fam[-1]}'/'training'/(k+'.json')
        d=json.loads(path.read_text())
        pal=sorted({v for a in d['train'] for v in flat(a['output'])})
        assert len(pal)==2
        counts=collections.Counter(v for a in d['train'] for v in flat(a['input']))
        bg=min(counts,key=lambda x:(-counts[x],x))
        scope=f'{fam.replace("-","")}_{k}'
        support=[];test=[]
        # Raw pixel extraction runs in actual native Ebo.
        for i,a in enumerate(d['train']):
            rs=cli(ebo,HERE/'arc.ebo','rows',a['input'],bg,f'{scope}_d{i}')
            if shape(a['input'])!=shape(a['output']):raise AssertionError(k)
            support.extend(dict(row=r,label=pal.index(z)) for r,z in zip(rs,flat(a['output'])))
        s,v=split_arc(support,scope)
        for i,a in enumerate(d['test']):
            rs=cli(ebo,HERE/'arc.ebo','rows',a['input'],bg,f'{scope}_t{i}')
            y=[pal.index(x) if x in pal else -1 for x in flat(a['output'])] if shape(a['input'])==shape(a['output']) else [-1]*len(rs)
            assert len(rs)==len(y)
            test.extend(dict(row=r,label=z) for r,z in zip(rs,y))
        out.append(dict(scope=scope,kind='arc',family=fam,cohort=cohort,palette=pal,background=bg,
                        sha256=sha(path.read_bytes()),support=s,verification=v,test=test,
                        demoCells=len(support),grids=len(d['test'])))
    return out

def eligible_split(c):
    return all(2<=len(c[p])<=64 and len({x['label'] for x in c[p]})==2 for p in ('support','verification'))

def evaluate(ebo,case,state,mode,outdir,online=False):
    s,v,t=[case[p] for p in ('support','verification','test')]
    if not eligible_split(case):
        return dict(status='split-insufficient',mode=mode,scope=case['scope'],attempted=0,correct=False,testCells=len(t)),state
    p=cli(ebo,HERE/'cycle.ebo','propose',state,case['scope'],s,BUDGET,mode)
    a=cli(ebo,HERE/'cycle.ebo','advance',state,s,v,p,ONLINE_STEPS if online else 0)
    # Freeze decision before reading test labels, and write exact state.
    dump(outdir/f'{case["scope"]}_{mode}_{"online" if online else "frozen"}.json',dict(proposal=p,advance=a))
    ans=dict(scope=case['scope'],kind=case['kind'],mode=mode,status=a['status'],attempted=a['attempted'],
             alias=p['alias'],grammar=p['grammarSize'],consistent=p['consistent'],testCells=len(t),correct=False)
    if a['status']=='admitted':
        cap=a['capability'];candidate=cap['candidate'];rowset=[x['row'] for x in t]
        assert cli(ebo,HERE/'cycle.ebo','replayCapability',cap,s,v)
        pred=cli(ebo,HERE/'ledger.ebo','reuse',a['state'],case['scope'],rowset)
        # Another native Ebo invocation compiles and executes the generated module,
        # separate from discovery. Host writes text produced by Ebo verbatim.
        generated=outdir/'generated';generated.mkdir(exist_ok=True)
        shutil.copyfile(HERE/'relations.ebo',generated/'relations.ebo')
        path=generated/f'{case["scope"]}_{mode}_{"online" if online else "frozen"}.ebo'
        path.write_text(cap['source'])
        check=subprocess.run([str(ebo),'check',str(path)],capture_output=True,text=True,timeout=60)
        assert check.returncode==0,check.stderr
        actual=cli(ebo,path,'batch',rowset)
        expected=[predicate(r,candidate) for r in rowset]
        assert actual==pred==expected
        y=[x['label'] for x in t];hits=sum(x==z for x,z in zip(pred,y))
        ans.update(correct=hits==len(y),hits=hits,sourceParity=len(y),candidate=candidate,
                   parametersChanged=cap['parametersBefore']!=cap['parametersAfter'])
    else:assert a['state']==state
    return ans,a['state']

def negative_controls(ebo,case,state,admitted=None):
    s=case['support'];v=case['verification']
    p=cli(ebo,HERE/'cycle.ebo','propose',state,'negative',s,BUDGET,'exact')
    controls={}
    bad=copy.deepcopy(p);bad['supportHash']='wrong'
    controls['forged_proposal']=cli(ebo,HERE/'cycle.ebo','advance',state,s,v,bad,4,expect_error=True)
    controls['verification_replay']=cli(ebo,HERE/'cycle.ebo','advance',state,s,s,p,4,expect_error=True)
    f=copy.deepcopy(state);f['step']+=1
    controls['checkpoint_revision']=cli(ebo,HERE/'cycle.ebo','propose',f,'negative',s,BUDGET,'learned',expect_error=True)
    f=copy.deepcopy(state);f['checkpoint']='not_base64'
    controls['checkpoint_corrupt']=cli(ebo,HERE/'cycle.ebo','propose',f,'negative',s,BUDGET,'learned',expect_error=True)
    replay=copy.deepcopy(s);replay[0]['row']['id']='different_id';replay[0]['row']['edges'].reverse()
    controls['reordered_same_content']=cli(ebo,HERE/'cycle.ebo','advance',state,s,replay,p,4,expect_error=True)
    identical=copy.deepcopy(s[0]);identical['row']['id']='same_graph_other_label';identical['label']=1-identical['label']
    aliased=s+[identical]
    q=cli(ebo,HERE/'cycle.ebo','propose',state,'impossible',aliased,BUDGET,'exact')
    assert q['alias'] and q['consistent']==0
    a=cli(ebo,HERE/'cycle.ebo','advance',state,aliased,v,q,4)
    assert a['status']=='refused' and a['state']==state
    controls['irreducible_alias']='refused unchanged'
    conflicting=copy.deepcopy(v[0]);conflicting['row']['id']='conflicting_verification';conflicting['label']=1-conflicting['label']
    a=cli(ebo,HERE/'cycle.ebo','advance',state,s,v+[conflicting],p,4)
    assert a['status']=='refused' and a['state']==state
    controls['refuting_confirmation']='refused unchanged'
    malformed=copy.deepcopy(p['proposed'][0]);malformed['left']['key']='bad"source'
    controls['malformed_generated_source']=cli(ebo,HERE/'cycle.ebo','program',malformed,expect_error=True)
    if admitted:
        controls['wrong_scope']=cli(ebo,HERE/'ledger.ebo','reuse',admitted,'unknown',[v[0]['row']],expect_error=True)
    return controls

def main():
    ap=argparse.ArgumentParser();ap.add_argument('--ebo',type=pathlib.Path,default=pathlib.Path.home()/'.cargo/bin/ebo');ap.add_argument('--output',type=pathlib.Path,required=True);ap.add_argument('--no-arc',action='store_true');args=ap.parse_args()
    out=args.output;out.mkdir(parents=True,exist_ok=False)
    ebo=args.ebo.resolve()
    source,target=synthetic();selection=[] if args.no_arc else arc_selection()
    # Freeze generator, source and target manifest and public task IDs before
    # executing a policy. Targets (including the scorer) never go to training.
    panel=dict(seed=SEED,budget=BUDGET,steps=STEPS,onlineSteps=ONLINE_STEPS,source=source,target=target,arcSelection=selection)
    dump(out/'frozen-panel.json',panel)
    pins={p.name:sha(p.read_bytes()) for p in (HERE/'relations.ebo',HERE/'cycle.ebo',HERE/'ledger.ebo',HERE/'arc.ebo',HERE/'experiment.py',out/'frozen-panel.json')}
    pins['ebo']=sha(ebo.read_bytes());dump(out/'frozen-sha256.json',pins)
    # ARC feature generation only calls native raw-input adapter; no model.
    arcs=arc_panel(ebo,selection);dump(out/'arc-panel.json',arcs)
    tr=cli(ebo,HERE/'cycle.ebo','trainSources',[{k:x[k] for k in ('support','verification')} for x in source],STEPS)
    dump(out/'trained.json',tr);print('source training',tr['samples'],tr['positives'],tr['lossBefore'],tr['lossAfter'],flush=True)
    original=tr['state'];allcases=target+arcs;results=[]
    online=original
    for c in allcases:
        for mode in ('symbolic','untrained','learned','exact'):
            ans,_=evaluate(ebo,c,original,mode,out);results.append(ans)
        if c['kind']=='synthetic':
            ans,online=evaluate(ebo,c,online,'learned',out,True)
            ans['mode']='online';results.append(ans)
        print(c['scope'],[(x['mode'],x['status'],x['correct'],x['attempted']) for x in results if x['scope']==c['scope']],flush=True)
        dump(out/'partial.json',results)
    graph=cli(ebo,HERE/'ledger.ebo','graphReceipt',online);assert graph['valid']
    controls=negative_controls(ebo,target[0],original,online)
    dump(out/'online-state.json',online)
    # Serializing actual RDF data through native Ebo save rather than constructing
    # RDF in Python. Wrapper embeds portable state JSON as a string literal.
    generated=out/'generated';generated.mkdir(exist_ok=True)
    for file in ['relations.ebo','cycle.ebo','ledger.ebo']:shutil.copyfile(HERE/file,generated/file)
    wrapper=generated/'persisted.ebo'
    wrapper.write_text('...std::prelude.\n...std::json.\nledger = src::ledger.\nstate = parseJson('+json.dumps(canon(online))+').\npub catalog = ledger::libraryGraph(state).\npub persist(data,request) = (commit:true,value:"saved",delete:graph {},insert:catalog).\n')
    empty=out/'empty.ebo';empty.write_text('')
    db=out/'capabilities.db'
    def run(*cmd):
        p=subprocess.run([str(ebo),*map(str,cmd)],capture_output=True,text=True,timeout=120)
        assert p.returncode==0,p.stderr
        return p.stdout
    run('db','commit',db,0,empty)
    dbreceipt=json.loads(run('db','write',db,1,wrapper,'persist','{}'))
    assert dbreceipt['committed'] and dbreceipt['revision']==2
    (out/'catalog.ebo').write_text(run('db','show',db,2))
    (out/'capabilities.trig').write_text(run('data','export','--format','trig',out/'catalog.ebo'))
    graph['persistedQuads']=dbreceipt['receipt']['added']
    graph['dbRevision']=dbreceipt['revision']
    graph['replayCertificates']=len(online['library'])
    for cap in online['library']:
        c=next(x for x in target if x['scope']==cap['scope'])
        assert cli(ebo,HERE/'cycle.ebo','replayCapability',cap,c['support'],c['verification'])
    report=dict(training={k:v for k,v in tr.items() if k!='state'},results=results,ledger=graph,
                originalCheckpoint=cli(ebo,HERE/'cycle.ebo','checkpointReceipt',original),
                onlineCheckpoint=cli(ebo,HERE/'cycle.ebo','checkpointReceipt',online),
                controls=controls,arcSelection=selection)
    dump(out/'summary.json',report)
    print('ledger',graph,'controls',len(controls),flush=True)
if __name__=='__main__':main()
