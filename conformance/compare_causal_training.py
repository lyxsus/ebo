"""Cross-check every optimizer step of the small causal Ebo example."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import torch
import torch.nn.functional as F


def compare(binary: Path, src: Path) -> None:
    torch.set_num_threads(1)
    torch.set_default_dtype(torch.float64)
    examples = Path(__file__).resolve().parents[1] / "examples" / "training"
    code = (examples / "causal.ebo").read_text(encoding="utf-8")
    code += """
    flat(p)=[toList(p[0][0]),toList(p[0][1]),toList(p[1][0]),toList(p[1][1])].
    report(s)=[loss(s::params),validation(s::params),flat(s::params),
               flat(gradient(loss,s::params)),flat(s::first),flat(s::second)].
    s0=initial.
    """
    for i in range(32):
        code += f"s{i + 1}=update(s{i},{i}).\n"
    code += "history=[" + ",".join(f"report(s{i})" for i in range(33)) + "]."
    src.write_text(code, encoding="utf-8")
    raw = subprocess.check_output(
        [binary, "run", "--checked", "--json", "--select", "history", src]
    )
    history = json.loads(raw)["values"]["history"]
    assert len(history) == 33
    params = [
        torch.tensor([[0.3, -0.2], [0.5, 0.1], [-0.2, 0.4]]),
        torch.zeros(2, 3),
        torch.tensor([[-0.2, 0.5], [0.3, 0.1], [0.4, -0.2]]),
        torch.zeros(2, 3),
    ]
    for p in params:
        p.requires_grad_()
    opt = torch.optim.AdamW(params, lr=0.06, weight_decay=0, foreach=False)

    def norm(x):
        return x * torch.rsqrt(x.square().mean(-1, True) + 1e-5)

    def loss(ids):
        x = torch.eye(3)[ids[:-1]]
        z = norm(x)
        q = z + z @ params[0] @ params[1]
        scores = (q @ z.T) / (3**0.5)
        masked = torch.triu(torch.ones_like(scores, dtype=torch.bool), diagonal=1)
        weights = scores.masked_fill(masked, -torch.inf).softmax(-1)
        x = x + weights @ z
        hidden = norm(x + 0.2 * F.gelu(norm(x)))
        logits = hidden + hidden @ params[2] @ params[3]
        return F.cross_entropy(logits, torch.tensor(ids[1:]))

    def close(actual, expected):
        torch.testing.assert_close(torch.tensor(actual), expected, rtol=1e-8, atol=1e-10)

    for i, (train, valid, values, grads, first, second) in enumerate(history):
        opt.zero_grad()
        current = loss([0, 1, 2, 0, 1, 2, 0])
        close(train, current)
        close(valid, loss([1, 2, 0, 1, 2]))
        current.backward()
        for j, p in enumerate(params):
            close(values[j], p)
            close(grads[j], p.grad)
            for got, label in [(first, "exp_avg"), (second, "exp_avg_sq")]:
                close(got[j], opt.state.get(p, {}).get(label, torch.zeros_like(p)))
        if i < 32:
            opt.step()
    print("All 33 CPU states matched for two losses, four adapter matrices, gradients and moments")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with TemporaryDirectory() as temp:
        compare(parser.parse_args().binary.resolve(), Path(temp) / "causal.ebo")
