"""Compare checkpointed higher-order actions with a full PyTorch graph."""

import argparse
import json
import math
import os
import subprocess
import sys
import time
from itertools import combinations
from pathlib import Path
from tempfile import TemporaryDirectory, TemporaryFile

import torch
from safetensors.torch import save_file
from torch import nn
from torch.func import functional_call

from .compare_resident import serve, supply

CONTROLLER = Path(__file__).resolve().parents[1] / "examples/training/meta-controller.ebo"
PROGRAM = """
...std::prelude.
...std::nn::prelude.
model = src::"./controller.ebo".
m = src::"./examples.safetensors".
support = (x: m::sx, y: m::sy).
query = (x: m::qx, y: m::qy).
p = [m::w, m::b, m::v, m::c].
initial = adamw(p,rate:0.01,decay:0).
plan = (innerRate: RATE, decay: DECAY, chunkSize: CHUNK, direct: DIRECT).
update = model::step(initial,support,query,m::hypotheses,plan).
state = update::state.
unpack(t) = map(j => toList(t[j]),[0,1,2,3]).
test = [update::loss,unpack(update::gradients),unpack(state::first),unpack(state::second),unpack(state::params)].
"""


RESTART = """
{ toBase64 } = std::binary.
advance(s,i) = model::step(s,support,query,m::hypotheses,plan)::state.
receipt(s) = [s::step,toBase64(trainingCheckpoint(s))].
complete = receipt(iterate(initial,5,advance)).
first = receipt(iterate(initial,2,advance)).
continued = restoreTraining(initial,observe("restart",Bytes)).
answer = receipt(iterate(continued,3,advance)).
"""


def restart(binary, device, folder, rows, groups, size):
    """Compare five epochs with a separate process restoring after step two."""
    path = folder / "meta.ebo"
    path.write_text(path.read_text() + RESTART)
    chunks = 2 * math.ceil(rows / size) + math.ceil((groups - rows) / size)

    def run(target):
        output = subprocess.check_output(
            [
                binary,
                "run",
                "--offline",
                "--checked",
                "--json",
                "--device",
                device,
                "--select",
                target,
                path,
            ]
        )
        report = json.loads(output)
        return report["values"][target], report["device"][0]

    (epochs, full), work = run("complete")
    (half, saved), first = run("first")
    assert (epochs, half) == (5, 2)
    assert work["chunks"] == 5 * chunks and first["chunks"] == 2 * chunks
    with serve(binary, path, ["restart"], device) as request:
        pending = request("start", "restart-meta")
        assert pending["pending"]["channel"] == "restart"
        assert pending["work"]["chunks"] == 0
        state = supply(request, pending, saved)
        assert state["state"] == "done" and state["result"] == [epochs, full]
        resumed = state["work"]
        assert resumed["chunks"] == 3 * chunks
    for counter in ("peakTapeCells", "peakMetalScratchBytes"):
        assert first[counter] == work[counter] == resumed[counter]
    print(
        device,
        "five-step training checkpoint equals two plus three",
        "chunks per step",
        chunks,
        "peak tape cells",
        work["peakTapeCells"],
        flush=True,
    )


def measured(args):
    """Read per-child peak RSS on Darwin and Linux. Excludes the Python oracle."""
    if not hasattr(os, "wait4") or sys.platform not in ("darwin", "linux"):
        out = subprocess.run(args, check=False, capture_output=True, text=True)
        return out, None
    with TemporaryFile() as stdout, TemporaryFile() as stderr:
        with subprocess.Popen(args, stdout=stdout, stderr=stderr) as process:
            _, status, usage = os.wait4(process.pid, 0)
            process.returncode = os.waitstatus_to_exitcode(status)
        stdout.seek(0)
        stderr.seek(0)
        result = subprocess.CompletedProcess(
            args, process.returncode, stdout.read().decode(), stderr.read().decode()
        )
        peak = usage.ru_maxrss / (1024**2 if sys.platform == "darwin" else 1024)
        return result, round(peak, 2)


# The original, explicit chain rule stays fixed as the host migrates.
# The CPU control receives 128 states (32K hidden activations) per slice.
MANUAL = """
...std::prelude.
...std::nn::prelude.
...std::diff::prelude.
m = src::"./examples.safetensors".
axes = [0,1,2,3].
predict(p,x) = linear(tanh(linear(x,p[0])+p[1]),p[2])+p[3].
massLoss(mass) = -mean(log(relu(mass-0.000000001)+0.000000001)).
loss(p,d) = {
    z = predict(p,d[0]).
    prob = softmax(reshape(z,[count(d[1]),8]) @ transpose(m::hypotheses,0,1)).
    massLoss(meanLast(reshape(prob,[count(d[1]),1,28])*d[1])*28)
}.
derivative(p,d) = gradient(q => loss(q,d),p).
advance(s,g) = adamw(s,map(i => g[i]+DECAY*s::params[i],axes)).
weighted(s,i) = [s[0],s[1],map(j => s[2][j]+s[0][i][j]*(count(s[1][i][0])/s[3]),axes),s[3]].
average(gs,ds) = iterate([gs,ds,map(j => gs[0][j]*0,axes),sum(map(d => count(d[0]),ds))],count(ds),weighted)[2].
gradMean(p,ds) = average(map(d => derivative(p,d),ds),ds).
curvature(p,v,ds) = average(map(d => hvp(q => loss(q,d),p,v),ds),ds).
adapt(p,g,rate) = map(i => p[i]-rate*g[i],axes).
joint(g,v,h,rate) = map(j => (2*g[j]+v[j]-rate*h[j])/3,axes).
chainRule(p,g,v,ds,rate) = joint(g,v,curvature(p,v,ds),rate).
innerStep(p,g,f,rate) = chainRule(p,g,gradMean(adapt(p,g,rate),f[1]),f[0],rate).
metaUpdate(s,f,rate) = advance(s,innerStep(s::params,gradMean(s::params,f[0]),f,rate)).
p = [m::w,m::b,m::v,m::c].
s = metaUpdate(adamw(p,rate:0.01,decay:0),[SUPPORT,QUERY],RATE).
asLists(v) = map(j => toList(v[j]),axes).
test = [asLists(s::params),asLists(s::first),asLists(s::second)].
"""


def explicit_hvp(binary, folder, tensors, rate, decay):
    """Independent chunk gradients, query direction and Hessian actions."""
    pieces = {k: tensors[k] for k in ("w", "b", "v", "c", "hypotheses")}

    def subset(key):
        xs = tensors[key + "x"].reshape(-1, 8, 14)
        ys = tensors[key + "y"].reshape(-1, 4, 28)
        names = []
        for i in range(0, len(ys), 128):
            prefix = f"{key}{i}"
            pieces[prefix + "x"] = xs[i : i + 128].reshape(-1, 14)
            pieces[prefix + "y"] = ys[i : i + 128]
            names.append(f"[m::{prefix}x,m::{prefix}y]")
        return "[" + ",".join(names) + "]"

    source = MANUAL.replace("SUPPORT", subset("s")).replace("QUERY", subset("q"))
    path = folder / "manual.ebo"
    path.write_text(source.replace("RATE", str(rate)).replace("DECAY", str(decay)))
    save_file(pieces, str(folder / "examples.safetensors"))
    args = [
        binary,
        "run",
        "--checked",
        "--offline",
        "--device",
        "cpu",
        "--json",
        "--select",
        "test",
        path,
    ]
    doc = json.loads(subprocess.check_output(args))
    assert doc["device"][0]["chunks"] == 0
    return [[torch.tensor(t) for t in part] for part in doc["values"]["test"]]


def compare(
    binary, device, folder, groups, chunk, rate, decay, check_limits=False, manual_hvp=False
):
    torch.manual_seed(38)
    model = nn.Sequential(nn.Linear(14, 32), nn.Tanh(), nn.Linear(32, 1))
    x = torch.randn(groups, 2, 8, 14)
    y = torch.randint(0, 2, (groups, 2, 4, 28)).float()
    h = torch.tensor(
        [[int(a in pair) for a in range(8)] for pair in combinations(range(8), 2)]
    ).float()
    support = torch.arange(groups) % 3 != 0
    params = dict(model.named_parameters())
    leaves = [p.detach().clone() for p in params.values()]
    tensors = dict(zip("wbvc", leaves, strict=True))
    tensors.update(sx=x[support], sy=y[support], qx=x[~support], qy=y[~support], hypotheses=h)
    if manual_hvp:
        prior, prior_m, prior_v = explicit_hvp(binary, folder, tensors, rate, decay)
    save_file(tensors, str(folder / "examples.safetensors"))
    path = folder / "meta.ebo"
    source = PROGRAM.replace("RATE", str(rate)).replace("DECAY", str(decay))
    (folder / "controller.ebo").write_text(CONTROLLER.read_text())
    path.write_text(source.replace("CHUNK", str(chunk)).replace("DIRECT", str(chunk == 0).lower()))

    def loss(p, idx):
        scores = functional_call(model, p, x[idx]).squeeze(-1)
        probs = (scores @ h.T).softmax(-1)
        return -(probs.unsqueeze(-2) * y[idx]).sum(-1).clamp_min(1e-9).log().mean()

    train = loss(params, support)
    g = torch.autograd.grad(train, tuple(params.values()), create_graph=True)
    inner = {key: v - rate * a for (key, v), a in zip(params.items(), g, strict=True)}
    objective = (2 * train + loss(inner, ~support)) / 3
    opt = torch.optim.Adam(model.parameters(), lr=0.01, weight_decay=decay)
    objective.backward()
    opt.step()

    args = [binary, "run", "--checked", "--json", "--device", device, "--select", "test", path]
    start = time.perf_counter()
    out, rss = measured(args)
    elapsed = time.perf_counter() - start
    if check_limits and chunk == 0 and groups == 1152:
        assert out.returncode and "N003" in out.stderr and "tape budget" in out.stderr, out.stderr
        print(device, groups, "unchunked control hit N003, peak child RSS MiB", rss, flush=True)
        return
    if out.returncode:
        raise ValueError(out.stderr)
    result = json.loads(out.stdout)
    work = result["device"][0]
    assert work["cpuProducts" if device == "metal" else "metalProducts"] == 0, work
    assert work[device + "Products"] > 0, work
    assert (work["peakMetalScratchBytes"] > 0) == (device == "metal"), work
    if chunk:
        train_rows = int(support.sum())
        expected_chunks = 2 * math.ceil(train_rows / chunk) + math.ceil(
            (groups - train_rows) / chunk
        )
        assert work["chunks"] == expected_chunks, work
        if chunk <= 64:
            assert work["peakTapeCells"] < 2_100_000, work
    loss_value, grad, first, second, updated = result["values"]["test"]
    print(
        f"{device} groups={groups} chunk={chunk} rate={rate} decay={decay} loss={loss_value:.9f} wall={elapsed:.3f}s",
        "peak child RSS MiB",
        rss,
        work,
        flush=True,
    )
    torch.testing.assert_close(torch.tensor(loss_value), objective.detach(), atol=1e-5, rtol=1e-4)
    # Isolate the optimizer from the different reduction trees. Feed
    # PyTorch the Ebo gradient and the same explicit coupled decay.
    shadow = [nn.Parameter(p.clone()) for p in leaves]
    for param, incoming in zip(shadow, grad, strict=True):
        param.grad = torch.tensor(incoming, dtype=torch.float32) + decay * param.detach()
    torch.optim.Adam(shadow, lr=0.01).step()
    optimizer_error = 0.0
    small_moments = 0
    update_outliers = 0
    errors = [0.0] * 4
    for i, param in enumerate(model.parameters()):
        a, m, v, new = [
            torch.tensor(t[i], dtype=torch.float32) for t in (grad, first, second, updated)
        ]
        if param is model[-1].bias:
            # Every pair has two members. Adding b to each score shifts
            # every logit by 2b, so both derivatives are exactly zero in
            # real arithmetic. Check each reduction against that oracle.
            assert (h.sum(1) == 2).all()
            rounding = torch.finfo(a.dtype).eps / 2
            for derivative in (a, param.grad):
                torch.testing.assert_close(
                    derivative, torch.zeros_like(a), atol=rounding, rtol=0
                )
            torch.testing.assert_close(m, 0.1 * (a + decay * leaves[i]), atol=2e-9, rtol=1e-4)
        else:
            torch.testing.assert_close(a, param.grad, atol=2e-8, rtol=1e-4)
            torch.testing.assert_close(m, opt.state[param]["exp_avg"], atol=2e-9, rtol=1e-4)
        torch.testing.assert_close(v, opt.state[param]["exp_avg_sq"], atol=1e-11, rtol=1e-4)
        expected = leaves[i] - 0.01 * (m / 0.1) / ((v / 0.001).sqrt() + 1e-8)
        torch.testing.assert_close(new, expected, atol=1e-7, rtol=1e-6)
        torch.testing.assert_close(new, shadow[i].detach(), atol=1e-7, rtol=1e-6)
        optimizer_error = max(optimizer_error, float((new - shadow[i].detach()).abs().max()))
        resolved = opt.state[param]["exp_avg"].abs() > 1e-7
        small_moments += int((~resolved).sum())
        outliers = ~torch.isclose(new, param.detach(), atol=1e-5, rtol=1e-4)
        update_outliers += int(outliers.sum())
        torch.testing.assert_close(new[resolved], param.detach()[resolved], atol=1e-5, rtol=1e-4)
        for j, (actual, ref) in enumerate(
            [
                (a, param.grad),
                (m, opt.state[param]["exp_avg"]),
                (v, opt.state[param]["exp_avg_sq"]),
                (new, param.detach()),
            ]
        ):
            errors[j] = max(errors[j], float((actual - ref).abs().max()))
    with torch.no_grad():
        got = dict(zip(params, map(torch.tensor, updated), strict=True))
        pred = (functional_call(model, got, x).squeeze(-1) @ h.T).softmax(-1)
        ref = (model(x).squeeze(-1) @ h.T).softmax(-1)
        torch.testing.assert_close(pred, ref, atol=5e-6, rtol=1e-4)
        assert torch.equal(pred.argmax(-1), ref.argmax(-1))
        if manual_hvp:
            control = dict(zip(params, prior, strict=True))
            old = (functional_call(model, control, x).squeeze(-1) @ h.T).softmax(-1)
            torch.testing.assert_close(pred, old, atol=5e-6, rtol=1e-4)
            assert torch.equal(pred.argmax(-1), old.argmax(-1))
            for i, w in enumerate(prior):
                m = torch.tensor(first[i])
                v = torch.tensor(second[i])
                torch.testing.assert_close(m, prior_m[i], atol=2e-9, rtol=1e-4)
                torch.testing.assert_close(v, prior_v[i], atol=1e-11, rtol=1e-4)
                resolved = prior_m[i].abs() > 1e-7
                torch.testing.assert_close(
                    torch.tensor(updated[i])[resolved], w[resolved], atol=1e-5, rtol=1e-4
                )
            print(
                "manual HVP max probability error",
                float((pred - old).abs().max()),
                "matching decisions",
                groups * 2,
                flush=True,
            )
    print(
        "max abs [gradient, first, second, update]",
        errors,
        "Adam on Ebo gradients",
        optimizer_error,
        "outside direct update tolerance / small moments / total",
        (update_outliers, small_moments, sum(p.numel() for p in leaves)),
        "probability",
        float((pred - ref).abs().max()),
        "matching decisions",
        groups * 2,
        flush=True,
    )
    return work


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--device", choices=["cpu", "metal"], default="cpu")
    parser.add_argument("--groups", type=int, default=576)
    parser.add_argument("--chunk", type=int, default=64, help="0 selects the unchunked reference")
    parser.add_argument("--sweep", action="store_true")
    parser.add_argument(
        "--limits",
        action="store_true",
        help="check the trace guard and fixed-chunk memory across batch sizes",
    )
    parser.add_argument(
        "--restart",
        action="store_true",
        help="also compare five steps with a step-two checkpoint and a fresh process",
    )
    parser.add_argument(
        "--manual-hvp",
        action="store_true",
        help="also compare the original Apprentice controller with hand-composed chunked HVPs",
    )
    args = parser.parse_args()
    if args.manual_hvp and (args.groups != 576 or args.limits or not args.chunk):
        parser.error("--manual-hvp uses the 576-group chunked fixture")
    if args.restart and (args.limits or args.sweep or args.chunk == 0):
        parser.error("--restart requires one chunked case")
    if args.groups < 3 or args.chunk < 0 or (args.sweep and args.limits):
        parser.error("expected groups >= 3, chunk >= 0 and at most one suite")
    torch.set_num_threads(1)
    with TemporaryDirectory() as folder:
        cases = [(0.0005, 0.25)]
        if args.sweep:
            cases += [(0.0, 0.25), (0.0005, 0.1), (0.0005, 0.5)]
        if args.limits:
            peaks = []
            for n, size in [(576, 0), (576, 64), (1152, 0), (1152, 64), (2304, 64)]:
                work = compare(
                    args.binary.resolve(), args.device, Path(folder), n, size, 0.25, 0.0005, True
                )
                if size:
                    peaks.append((work["peakTapeCells"], work["peakMetalScratchBytes"]))
            assert len(set(peaks)) == 1, peaks
            cases = []
        for decay, rate in cases:
            compare(
                args.binary.resolve(),
                args.device,
                Path(folder),
                args.groups,
                args.chunk,
                rate,
                decay,
                manual_hvp=args.manual_hvp,
            )
            if args.restart:
                restart(
                    args.binary.resolve(),
                    args.device,
                    Path(folder),
                    args.groups * 2 // 3,
                    args.groups,
                    args.chunk,
                )
