"""Independent forward and reverse derivatives with shared inputs, keys tested in Rust."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import torch
from torch.nn import functional as F


def check(binary: Path, src: Path) -> None:
    torch.set_num_threads(1)
    rng = torch.Generator().manual_seed(270627)
    cases = 0

    def check_precision(dtype, tol):
        nonlocal cases
        prefix = "Float32" if dtype == torch.float32 else "Float64"

        def draw(*shape):
            return torch.randn(*shape, dtype=dtype, generator=rng)

        def ebo(x):
            return prefix + json.dumps(x.tolist())

        def close(x, y):
            torch.testing.assert_close(torch.as_tensor(x, dtype=dtype), y, atol=tol, rtol=tol)

        w, b, a = draw(4, 4), draw(4), draw(4)
        cases_to_check = [
            (
                "softmax(tanh(gather(x,[1,0,1]) @ W + b))",
                lambda x: torch.softmax(torch.tanh(x[[1, 0, 1]] @ w + b), -1),
            ),
            ("layerNorm(x, a, b, 0.00001)", lambda x: F.layer_norm(x, (4,), a, b, 1e-5)),
            (
                "rmsNorm(x, a, 0.00001)",
                lambda x: x * torch.rsqrt(x.square().mean(-1, True) + 1e-5) * a,
            ),
            ("silu(x) + sigmoid(x)", lambda x: F.silu(x) + x.sigmoid()),
            ("gelu(x) * geluNew(x)", lambda x: F.gelu(x) * F.gelu(x, approximate="tanh")),
            ("meanLast(transpose(x) @ x)", lambda x: (x.T @ x).mean(-1, True)),
            ("x ^ 3 + sin(x) - cos(x)", lambda x: x**3 + x.sin() - x.cos()),
            ("log(1 + exp(x))", lambda x: (1 + x.exp()).log()),
            ("x @ transpose(x) @ x", lambda x: x @ x.T @ x),
            ("x / (1 + norm(x))", lambda x: x / (1 + x.norm())),
            ("x @ W + x", lambda x: x @ w + x),
        ]
        for i, (expr, func) in enumerate(cases_to_check):
            shape = (2, 3, 4) if i == len(cases_to_check) - 1 else (3, 4)
            x, v = draw(*shape), draw(*shape)
            y, jv = torch.func.jvp(func, (x,), (v,))
            u = draw(*y.shape)
            (jt_u,) = torch.func.vjp(func, x)[1](u)
            src.write_text(
                f"""X = {ebo(x)}. V = {ebo(v)}. U = {ebo(u)}.
                W = {ebo(w)}. a = {ebo(a)}. b = {ebo(b)}.
                f(x) = {expr}.
                loss(x) = sum(f(x) * U).
                pair = valueAndGrad(loss,X).
                jv = jvp(f,X,V). jtu = vjp(f,X,U).
                test = [toList(jv), toList(jtu), pair[0], toList(pair[1]),
                        sum(jv*U), sum(jtu*V)].""",
                encoding="utf-8",
            )
            try:
                raw = subprocess.check_output(
                    [binary, "run", "--checked", "--json", "--select", "test", src]
                )
                got = json.loads(raw)["values"]["test"]
                close(got[0], jv)
                close(got[1], jt_u)
                close(got[2], (y * u).sum())
                close(got[3], jt_u)
                close(got[4], (jv * u).sum())
                close(got[5], (jv * u).sum())
                if dtype == torch.float64:
                    h = 1e-5
                    fd = ((func(x + h * v) - func(x - h * v)) * u).sum() / (2 * h)
                    torch.testing.assert_close(
                        torch.tensor(got[5], dtype=dtype), fd, rtol=2e-7, atol=2e-8
                    )
            except Exception:
                print("failed", dtype, expr)
                raise
            cases += 1

    for dtype, tol in [(torch.float32, 4e-5), (torch.float64, 3e-10)]:
        check_precision(dtype, tol)
    print(f"{cases} dense Float32/64 compositions agree with PyTorch JVP/VJP and adjoint tests")
    print(f"{cases // 2} centered Float64 directional differences agree")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with TemporaryDirectory() as temp:
        check(parser.parse_args().binary.resolve(), Path(temp) / "derivative.ebo")
