"""Compare nested gradients, explicit Hessian blocks and matrix-free actions."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import torch


def check(binary: Path, src: Path) -> None:
    torch.set_num_threads(1)
    rng = torch.Generator().manual_seed(280628)
    count = 0

    def check_precision(dtype, tol):
        nonlocal count
        prefix = "Float32" if dtype == torch.float32 else "Float64"

        def draw(*shape):
            return torch.randn(*shape, dtype=dtype, generator=rng)

        def ebo(x):
            return prefix + json.dumps(x.tolist())

        def close(x, y):
            torch.testing.assert_close(torch.as_tensor(x, dtype=dtype), y, atol=tol, rtol=tol)

        w, b = draw(3, 3) * 0.5, draw(3, 2)
        eye = torch.eye(3, dtype=dtype)
        for expr, fn in [
            ("softmax(gather(x,[1,1,0]) @ W)", lambda x: (x[[1, 1, 0]] @ w).softmax(-1)),
            ("gelu(x) + tanh(x) * x", lambda x: torch.nn.functional.gelu(x) + x.tanh() * x),
            ("solve(I + transpose(x) @ x, B)", lambda x: torch.linalg.solve(eye + x.T @ x, b)),
            ("meanLast(x @ transpose(x))", lambda x: (x @ x.T).mean(-1, True)),
        ]:
            x = draw(2, 3)
            v = draw(2, 3)

            def loss(z, fn=fn):
                return fn(z).square().mean()

            def unroll(rate, x=x):
                point = x.clone().requires_grad_()
                for _ in range(3):
                    (g,) = torch.autograd.grad(loss(point), point, create_graph=True)
                    point = point - rate * g
                return loss(point)

            src.write_text(
                f"""W = {ebo(w)}. B = {ebo(b)}. I = {ebo(eye)}. X = {ebo(x)}. V = {ebo(v)}.
                f(x) = {expr}. loss(x) = mean(square(f(x))).
                step(rate)(x,i) = x - rate * gradient(loss,x).
                unroll(rate) = loss(iterate(X,3,step(rate))).
                eta = {prefix}(0.01).
                test = [toList(jacobian(f,X)),toList(hessian(loss,X)),toList(hvp(loss,X,V)),
                        unroll(eta), gradient(unroll,eta), gradient(gradient(unroll))(eta)].""",
                encoding="utf-8",
            )
            try:
                raw = subprocess.check_output(
                    [binary, "run", "--checked", "--json", "--select", "test", src]
                )
                got = json.loads(raw)["values"]["test"]
                ref = torch.autograd.functional
                close(got[0], ref.jacobian(fn, x))
                close(got[1], ref.hessian(loss, x))
                close(got[2], ref.hvp(loss, x, v)[1])
                eta = torch.tensor(0.01, dtype=dtype, requires_grad=True)
                value = unroll(eta)
                (first,) = torch.autograd.grad(value, eta, create_graph=True)
                (second,) = torch.autograd.grad(first, eta)
                for a, e in zip(got[3:], [value, first, second], strict=True):
                    close(a, e)
            except Exception:
                print("failed", dtype, expr)
                raise
            count += 1

    for dtype, tol in [(torch.float32, 2e-4), (torch.float64, 2e-9)]:
        check_precision(dtype, tol)
    print(
        f"{count} CPU Jacobians, Hessians, HVPs and three-step first/second meta-gradients agreed"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with TemporaryDirectory() as temp:
        check(parser.parse_args().binary.resolve(), Path(temp) / "higher.ebo")
