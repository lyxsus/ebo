"""Local development adapters with separate observation/score functions.

The Ebo controller receives a finite candidate catalog and paid observations.
It never receives the chosen fixture world, future observations, or scorer.
Only the ARC adapter uses the public game SDK (offline; no game source read).
"""
import argparse
import collections
import hashlib
import itertools
import json
import logging
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent
ENGINE = ROOT / "engine.ebo"


def call(ebo, t, history, *, fail=False):
    result = subprocess.run([ebo, "apply", str(ENGINE), "investigate",
                             json.dumps([t, history], separators=(",", ":"))],
                            capture_output=True, text=True, timeout=120)
    if fail:
        assert result.returncode != 0, (t, history, result.stdout)
        return
    if result.returncode:
        raise RuntimeError(result.stderr)
    return json.loads(result.stdout)


def action(name, cost, requires=()):
    return dict(id=name, cost=cost, requires=list(requires))


def candidate(i, answer, outcomes, tier=0):
    return dict(id=f"h{i}", answer=answer, predictions=list(outcomes), tier=tier)


def task(scope, actions, hypotheses, budget=100, steps=6, risk=False, revision=0):
    return dict(scope=scope, revision=revision, actions=actions, hypotheses=hypotheses,
                budget=budget, maxActions=steps, allowRisk=risk)


def receipt(t, history, d, value, **extra):
    return dict(id=f"{t['scope']}:{len(history)}", scope=t["scope"],
                revision=t["revision"] + len(history), index=d["actionIndex"],
                actionId=d["actionId"], kind="observation", value=value, **extra)


def run(ebo, t, observe):
    history = []
    trace = []
    while True:
        d = call(ebo, t, history)
        trace.append(d)
        if d["status"] != "experiment":
            break
        a = t["actions"][d["actionIndex"]]
        assert a["id"] == d["actionId"]
        value, source = observe(a["id"])
        h = receipt(t, history, d, value, source=source)
        history.append(h)
    audit(t, history, trace)
    return {"task": t, "history": history, "trace": trace, "status": d["status"],
            "answer": d["answer"], "cost": d["spent"], "steps": len(history),
            "refuted": len(d["refuted"]), "expanded": any(q["expanded"] or
                any(s["revised"] for s in q["steps"]) for q in trace)}


def audit(t, history, trace):
    # Independent replay: use a set of model identifiers and filter one
    # observation at a time; recompute legal capabilities and charged cost.
    live = {h["id"]: h for h in t["hypotheses"]}
    used = set()
    spent = 0
    for i, decision in enumerate(trace):
        assert set(decision["compatible"]) == set(live)
        assert decision["spent"] == spent
        assert decision["remaining"] == t["budget"] - spent
        assert set(decision["refuted"]) == {h["id"] for h in t["hypotheses"]} - live.keys()
        legal = [a["id"] for k, a in enumerate(t["actions"])
                 if i < t["maxActions"] and k not in used and set(a["requires"]) <= used
                 and a["cost"] <= t["budget"] - spent]
        assert decision["legal"] == legal
        if i == len(history):
            assert decision["status"] != "experiment"
            if decision["status"] == "consensus":
                assert {h["answer"] for h in live.values()} == {decision["answer"]}
            if decision["status"] == "outside-model":
                assert not live and not decision["answer"]
            if decision["status"] == "unresolved":
                assert len({h["answer"] for h in live.values()}) > 1 and not decision["answer"]
            break
        r = history[i]
        assert r["kind"] == "observation" and r["scope"] == t["scope"]
        assert r["revision"] == t["revision"] + i
        assert decision["actionId"] in legal and r["actionId"] == decision["actionId"]
        assert r["index"] == decision["actionIndex"]
        j = r["index"]
        used.add(j)
        spent += t["actions"][j]["cost"]
        live = {k: h for k, h in live.items() if h["predictions"][j] == r["value"]}
    assert len(history) == len({r["id"] for r in history})


# Synthetic document capability: source metadata establishes which page
# contains a clause. The Ebo kernel sees only the observed typed value.
DOC_ACTIONS = [action("inspect-index", 4), action("read-page-1", 4, (0,)),
               action("read-page-2", 4, (0,)), action("read-threshold-boundary", 4),
               action("read-retention", 7)]


def doc_catalog():
    models = []
    for i, (layout, cap, member, inclusive, retention) in enumerate(itertools.product(range(2), repeat=5)):
        c = str(100 + 50 * cap)
        m = "member" if member else "anyone"
        b = "inclusive" if inclusive else "exclusive"
        pages = [f"TOTAL:{c}", f"AUDIENCE:{m}"]
        if layout:
            pages.reverse()
        answer = f"max={c};audience={m};boundary={b}"
        models.append(candidate(i, answer, [f"order:{layout}", *pages, b, str(30+30*retention)],
                                tier=0 if cap == member == inclusive else 1))
    return models


class Document:
    def __init__(self, layout, cap, member, inclusive, retention):
        self.cap, self.member, self.inclusive = 100+50*cap, bool(member), bool(inclusive)
        pages = [f"Invoice maximum amount: {self.cap} credits.",
                 f"Access restricted to members: {'yes' if member else 'no'}."]
        if layout:
            pages.reverse()
        self.pages = {"inspect-index": f"Contents: {'audience then amount' if layout else 'amount then audience'}",
                      "read-page-1": pages[0], "read-page-2": pages[1],
                      "read-threshold-boundary": "Threshold comparison: at most." if inclusive else "Threshold comparison: less than.",
                      "read-retention": f"Retention: {30+30*retention} days."}

    def read(self, action_id):
        s = self.pages[action_id]
        if s.startswith("Contents:"):
            v = "order:1" if "audience then" in s else "order:0"
        elif s.startswith("Invoice maximum"):
            v = "TOTAL:" + re.search(r"(\d+) credits", s).group(1)
        elif s.startswith("Access restricted"):
            v = "AUDIENCE:member" if s.endswith("yes.") else "AUDIENCE:anyone"
        elif s.startswith("Threshold"):
            v = "inclusive" if "at most" in s else "exclusive"
        else:
            v = re.search(r"(\d+) days", s).group(1)
        return v, {"text": s, "sha256": hashlib.sha256(s.encode()).hexdigest()}

    def check(self, answer):
        # Independent execution comparator over threshold, nearby values,
        # and both membership statuses. Do not compare a cached answer string.
        fields = dict(x.split("=") for x in answer.split(";"))
        derived_cap = int(fields["max"])
        for amount, member in itertools.product((0, 99, 100, 101, 149, 150, 151), (False, True)):
            expected = (amount <= self.cap if self.inclusive else amount < self.cap) and (member or not self.member)
            actual = (amount <= derived_cap if fields["boundary"] == "inclusive" else amount < derived_cap) and (member or fields["audience"] == "anyone")
            if actual != expected:
                return False
        return True


def documents(ebo):
    catalog = doc_catalog()
    out = []
    for i, world in enumerate(itertools.product(range(2), repeat=5)):
        doc = Document(*world)
        r = run(ebo, task(f"document:{i}", DOC_ACTIONS, catalog, steps=5), doc.read)
        r["verified"] = r["status"] == "consensus" and doc.check(r["answer"])
        assert r["verified"], r
        assert "read-retention" not in [x["actionId"] for x in r["history"]]
        out.append(r)
    # No budget: correct abstention; unreadable novel clause: refusal, not a guess.
    doc = Document(0, 0, 0, 0, 0)
    r = run(ebo, task("document:budget", DOC_ACTIONS, catalog, budget=0), doc.read)
    assert r["status"] == "unresolved" and not r["answer"]
    r["verified"] = True; out.append(r)
    def unreadable(a):
        return "unknown-format", {"text": "Threshold rule on a missing page"}
    r = run(ebo, task("document:unknown", DOC_ACTIONS, catalog), unreadable)
    assert r["status"] == "outside-model" and not r["answer"]
    r["verified"] = True; out.append(r)
    return out


UX_ACTIONS = [action("ask-output", 3), action("ask-audience", 3), action("ask-device", 6),
              action("ask-one-combined", 8)]


def ux_catalog():
    out = []
    for i, (output, audience, device) in enumerate(itertools.product(range(2), repeat=3)):
        o, a, d = ("table", "file")[output], ("private", "team")[audience], ("phone", "desktop")[device]
        out.append(candidate(i, f"{o}/{a}", [o,a,d,f"{o}/{a}"], tier=0 if output==audience else 1))
    return out


class Participant:
    def __init__(self, o, a, d):
        self.output, self.audience, self.device = ("table", "file")[o], ("private", "team")[a], ("phone", "desktop")[d]

    def reply(self, action_id):
        # Mock human, no real chat or publication. Replies depend on the
        # participant's private goal and not on controller predictions.
        value = {"ask-output": self.output, "ask-audience": self.audience,
                 "ask-device": self.device, "ask-one-combined": self.output+"/"+self.audience}[action_id]
        return value, {"participant": "synthetic", "question": action_id, "reply": value}

    def check(self, answer):
        o, a = answer.split("/")
        return o == self.output and a == self.audience


def ux(ebo):
    catalog = ux_catalog()
    out = []
    for i, w in enumerate(itertools.product(range(2), repeat=3)):
        p = Participant(*w)
        t = task(f"ux:{i}", UX_ACTIONS, catalog, steps=3)
        r = run(ebo, t, p.reply)
        r["verified"] = r["status"] == "consensus" and p.check(r["answer"])
        assert r["verified"] and r["cost"] == 6
        out.append(r)
    p = Participant(1,0,1)
    r = run(ebo, task("ux:decline", UX_ACTIONS, catalog), lambda a: ("declined",{"participant":"synthetic-decline"}))
    assert r["status"] == "outside-model" and not r["answer"]
    r["verified"] = True; out.append(r)
    # A goal revision is a new task; stale receipt must not be consumed.
    old = out[0]; t = {**old["task"],"revision":1}
    call(ebo,t,old["history"][:1],fail=True)
    p = Participant(1,1,0)
    r=run(ebo,t,p.reply)
    r["verified"] = r["status"] == "consensus" and p.check(r["answer"])
    assert r["verified"]
    out.append(r)
    return out


def arc(ebo, games_root, games_list, criterion=1):
    import numpy as np
    from arc_agi import Arcade, OperationMode
    from arcengine import GameAction
    logging.disable(logging.CRITICAL)
    sdk = Arcade(operation_mode=OperationMode.OFFLINE, environments_dir=str(games_root))
    games = json.loads(games_list.read_text())
    out, skipped = [], []
    for gid, seed in itertools.product(games, (11,12)):
        def new():
            e=sdk.make(gid,seed=seed)
            assert type(e).__name__=="LocalEnvironmentWrapper"
            obs=e.observation_space or e.reset()
            return e,np.asarray(obs.frame[-1],dtype=np.uint8)
        e, anchor=new()
        actnames=sorted(a.name for a in e.action_space if a.name!="RESET" and not a.is_complex())[:4]
        if not actnames:
            skipped.append({"game":gid,"seed":seed,"reason":"no simple public actions"})
            continue
        def digest(x): return hashlib.sha256(x.tobytes()).hexdigest()
        initial=digest(anchor)
        def probe(name):
            e,a=new()
            assert digest(a)==initial
            obs=e.step(GameAction[name],data={})
            z=np.asarray(obs.frame[-1],dtype=np.uint8)
            value="changed" if int(np.count_nonzero(a!=z)) >= criterion else "unchanged"
            return value,{"game":gid,"seed":seed,"before":digest(a),"after":digest(z),"changedPixels":int(np.count_nonzero(a!=z))}
        models=[]
        # Enumerate all response profiles, not actual ground truth. The
        # decision is the first in canonical action order with visible effect.
        for i, mask in enumerate(itertools.product((0,1),repeat=len(actnames))):
            answer=next((name for name,v in zip(actnames,mask) if v),"none")
            models.append(candidate(i,answer,["changed" if v else "unchanged" for v in mask],
                                    tier=0 if len(set(mask))==1 else 1))
        t=task(f"arc:{gid}:{seed}:{criterion}",[action(a,4) for a in actnames],models,steps=len(actnames))
        r=run(ebo,t,probe)
        # Separate scorer dispatch: re-run every candidate on a fresh initial
        # screen, after the controller has stopped. No labels fed into task.
        scores={a:probe(a)[0] for a in actnames}
        expected=next((a for a in actnames if scores[a]=="changed"),"none")
        r.update(verified=r["status"]=="consensus" and r["answer"]==expected,
                 scored_answer=expected, scorer_outcomes=scores,
                 replay_match=all(scores[z["actionId"]]==z["value"] for z in r["history"]))
        assert r["verified"] and r["replay_match"],r
        out.append(r)
    return out,skipped


def negative_controls(ebo):
    t=task("controls",[action("inspect",4),action("read",4,(0,))],
           [candidate(i,str(i),["meta",str(i)]) for i in range(2)],steps=2)
    d=call(ebo,t,[]); assert d["actionId"]=="inspect" and d["legal"]==["inspect"]
    o=receipt(t,[],d,"meta")
    d2=call(ebo,t,[o]); assert d2["actionId"]=="read"
    valid=receipt(t,[o],d2,"1")
    assert call(ebo,t,[o,valid])["answer"]=="1"
    cases={"read-before-unlock":[{**o,"index":1,"actionId":"read"}],
           "wrong-action-id":[{**o,"actionId":"read"}],"wrong-scope":[{**o,"scope":"other"}],
           "stale-revision":[{**o,"revision":2}],"forecast-as-evidence":[{**o,"kind":"prediction"}],
           "duplicate-receipt":[o,{**valid,"id":o["id"]}],"duplicate-action":[o,{**valid,"index":0,"actionId":"inspect"}],
           "receipt-after-stop":[o,valid,{**valid,"id":"again","revision":2}]}
    for name, rows in cases.items(): call(ebo,t,rows,fail=True)
    call(ebo,{**t,"budget":3},[o],fail=True)
    assert call(ebo,{**t,"budget":3},[])["status"]=="unresolved"
    return list(cases)+["over-budget", "budget-refusal"]


def main():
    p=argparse.ArgumentParser()
    p.add_argument("--ebo", required=True)
    p.add_argument("--games-root", type=pathlib.Path, action="append", default=[])
    p.add_argument("--games-list", type=pathlib.Path, action="append", default=[])
    p.add_argument("--arc-only", action="store_true")
    p.add_argument("--criterion", type=int, choices=(1,32), default=1)
    p.add_argument("--output", type=pathlib.Path, required=True)
    a=p.parse_args()
    if len(a.games_root)!=len(a.games_list) or (a.arc_only and not a.games_root): p.error("paired ARC arguments are required")
    result={"policy_sha256":hashlib.sha256(ENGINE.read_bytes()).hexdigest(),"negative_controls":negative_controls(a.ebo)}
    for domain,fun in ([] if a.arc_only else [("document",documents),("ux",ux)]):
        rows=fun(a.ebo); result[domain]=rows; print(domain,len(rows),flush=True)
    if a.games_root:
        rows,skipped=[],[]
        for gr,gl in zip(a.games_root,a.games_list):
            r,k=arc(a.ebo,gr,gl,a.criterion);rows+=r;skipped+=k;print("arc cohort",len(r),len(k),flush=True)
        result["arc"]=rows;result["arc_skipped"]=skipped;result["criterion"]=a.criterion;print("arc",len(rows),skipped,flush=True)
    a.output.write_text(json.dumps(result,indent=2))
    for domain in ["document","ux","arc"]:
        rows=result.get(domain,[])
        print(domain,dict(collections.Counter(x["status"] for x in rows)),sum(r["steps"] for r in rows),"probes",sum(r["expanded"] for r in rows),"expanded",flush=True)
    print("negative controls",len(result["negative_controls"]),flush=True)

if __name__=="__main__":main()
