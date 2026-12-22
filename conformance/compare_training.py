"""Check full optimizer traces on CPU with a separate PyTorch model."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import torch


def compare(binary: Path, path: Path) -> None:
    torch.set_num_threads(1)
    rng = torch.Generator().manual_seed(290629)
    steps = 0

    def check_precision(dtype, tol):
        nonlocal steps
        prefix = "Float32" if dtype == torch.float32 else "Float64"

        def draw(*shape):
            return torch.randn(*shape, dtype=dtype, generator=rng)

        def literal(x):
            return prefix + json.dumps(x.tolist())

        def close(got, expected):
            torch.testing.assert_close(torch.tensor(got, dtype=dtype), expected, atol=tol, rtol=tol)

        x = draw(8, 4)
        target = torch.tensor([0, 1, 2, 0, 1, 0, 2, 2])
        w0, b0 = draw(4, 3), draw(3)
        for kind in ("adamw", "sgd"):
            params = [w0.clone().requires_grad_(), b0.clone().requires_grad_()]
            if kind == "adamw":
                opts = "beta1:0.8,beta2:0.96,epsilon:0.000001"
                optimizer = torch.optim.AdamW(
                    params, lr=0.035, weight_decay=0.02, betas=(0.8, 0.96), eps=1e-6, foreach=False
                )
            else:
                opts = "momentum:0.7"
                optimizer = torch.optim.SGD(
                    params, lr=0.035, weight_decay=0.02, momentum=0.7, foreach=False
                )
            path.write_text(
                f"""X={literal(x)}. labels=Int64{json.dumps(target.tolist())}.
                p=[{literal(w0)},{literal(b0)}].
                loss(t)=crossEntropy(X @ t[0] + t[1],labels).
                s0={kind}(p,rate:0.035,decay:0.02,{opts},data:[X,labels]).
                update(s,i)={kind}(s,gradient(loss,s::params)).
                read(t)=[toList(t[0]),toList(t[1])].
                show(s)=[loss(s::params),read(gradient(loss,s::params)),read(s::params),
                         read(s::first),read(s::second),s::step].
                at(n)=show(iterate(s0,n,update)).
                test=map(at,[0,1,2,3,4,5,6,7,8]).""",
                encoding="utf-8",
            )
            raw = subprocess.check_output(
                [binary, "run", "--checked", "--json", "--select", "test", path]
            )
            history = json.loads(raw)["values"]["test"]
            assert len(history) == 9
            for i, (loss, grads, values, first, second, step) in enumerate(history):
                optimizer.zero_grad()
                current = torch.nn.functional.cross_entropy(x @ params[0] + params[1], target)
                current.backward()
                close(loss, current)
                assert step == i
                for j, param in enumerate(params):
                    close(values[j], param)
                    close(grads[j], param.grad)
                    zero = torch.zeros_like(param)
                    moments = optimizer.state.get(param, {})
                    name = "exp_avg" if kind == "adamw" else "momentum_buffer"
                    close(first[j], moments.get(name, zero))
                    close(second[j], moments.get("exp_avg_sq", zero))
                if i < 8:
                    optimizer.step()
                    steps += 1

    for dtype, tol in [(torch.float32, 1e-5), (torch.float64, 2e-12)]:
        check_precision(dtype, tol)
    print(f"{steps} Float32/64 SGD and AdamW updates matched CPU PyTorch, including both moments")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with TemporaryDirectory() as temp:
        compare(parser.parse_args().binary.resolve(), Path(temp) / "fit.ebo")
