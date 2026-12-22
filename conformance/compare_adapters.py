"""Independent LoRA, frozen symmetric quantization and surrogate checks on CPU."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import torch
from torch.nn.functional import cross_entropy


def symmetric(w, bits):
    qmax = 2 ** (bits - 1) - 1
    peak = w.abs().amax(-1)
    scales = torch.where(peak == 0, torch.ones_like(peak), peak / qmax)
    y = w / scales.unsqueeze(1)
    codes = (y.sign() * (y.abs() + 0.5).floor()).clamp(-qmax, qmax)
    return codes.to(torch.int64), scales, codes * scales.unsqueeze(1)


def packed(codes, bits):
    flat = codes.flatten().tolist()
    mask = (1 << bits) - 1
    value = sum((int(x) & mask) << (i * bits) for i, x in enumerate(flat))
    return value.to_bytes((bits * len(flat) + 7) // 8, "little").hex()


def compare(binary: Path, path: Path) -> None:
    torch.set_num_threads(1)
    rng = torch.Generator().manual_seed(300630)
    total, quantized = 0, 0

    def check_precision(dtype, tol):
        nonlocal total, quantized
        prefix = "Float32" if dtype == torch.float32 else "Float64"

        def draw(*dims):
            return torch.randn(*dims, generator=rng, dtype=dtype)

        def literal(x):
            return prefix + json.dumps(x.tolist())

        def close(got, want):
            torch.testing.assert_close(torch.tensor(got, dtype=dtype), want, atol=tol, rtol=tol)

        # Every signed code, halfway cases of both signs, an all-zero
        # channel, and an odd number of elements test packing boundaries.
        for bits in (4, 8):
            peak = 2 ** (bits - 1) - 1
            row = torch.arange(-peak, peak + 1, dtype=dtype)
            half = row / 2
            half[-1] = peak
            values = torch.stack([row, half, torch.zeros_like(row)])
            codes, scales, _ = symmetric(values, bits)
            path.write_text(
                f"w={literal(values)}. q=quantize(w,Int{bits}). "
                "test=[toList(q::codes),toHex(tensorBytes(q::codes)),toList(q::scales)].",
                encoding="utf-8",
            )
            raw = subprocess.check_output(
                [binary, "run", "--checked", "--json", "--select", "test", path]
            )
            actual, stored, scale = json.loads(raw)["values"]["test"]
            assert actual == codes.tolist()
            assert stored == packed(codes, bits)
            close(scale, scales)

        x = draw(6, 3).requires_grad_()
        w = draw(5, 3)
        a0, b0 = draw(3, 2), draw(2, 5)
        labels = torch.tensor([0, 1, 2, 3, 4, 0])
        for bits in (0, 4, 8):
            if bits:
                codes, scales, weight = symmetric(w, bits)
                base = f"freeze(quantize(W, Int{bits}))"
                extra = f"""
                    q(w)=fakeQuantize(w, Int{bits}, backward:"straightThrough").
                    qat(w)=crossEntropy(linear(X, q(w)),labels).
                    qatStep(s,i)=sgd(s,gradient(qat,s::params)).
                    qatState=iterate(sgd(W,rate:0.04,momentum:0.8),5,qatStep).
                    extra=[toHex(tensorBytes(base::codes)),toList(base::scales),
                           toList(dequantize(base)),toList(gradient(qat,W)),toList(qatState::params)]."""
            else:
                weight = w
                base = "freeze(W)"
                extra = "extra = []."
            path.write_text(
                f"""X={literal(x)}. W={literal(w)}.
                p=[{literal(a0)},{literal(b0)}].
                labels=Int64{json.dumps(labels.tolist())}. base={base}.
                model(t,x)=lora(x,base,t[0],t[1],0.75).
                loss(t)=crossEntropy(model(t,X),labels).
                dX=gradient(x=>crossEntropy(model(p,x),labels),X).
                update(s,i)=adamw(s,gradient(loss,s::params)).
                s0=adamw(p,rate:0.03,model:base).
                saved=trainingCheckpoint(iterate(s0,2,update)).
                end=iterate(restoreTraining(s0,saved),3,update).
                read(t)=[toList(t[0]),toList(t[1])].
                merged=mergeLora(base,p[0],p[1],0.75).
                {extra}
                test=[toList(model(p,X)),toList(linear(X,merged)),loss(p),read(gradient(loss,p)),
                    toList(dX),read(end::params), loss(end::params), extra].""",
                encoding="utf-8",
            )
            raw = subprocess.check_output(
                [binary, "run", "--checked", "--json", "--select", "test", path]
            )
            logits, merged, initial, grads, dx, result, final, extra = json.loads(raw)["values"][
                "test"
            ]
            a, b = a0.clone().requires_grad_(), b0.clone().requires_grad_()
            opt = torch.optim.AdamW([a, b], lr=0.03, weight_decay=0, foreach=False)
            for i in range(6):
                y = x @ weight.T + 0.75 * (x @ a @ b)
                loss = cross_entropy(y, labels)
                if i == 0:
                    close(logits, y)
                    close(merged, y)
                    close(initial, loss)
                    for computed, actual in zip(
                        [*grads, dx],
                        torch.autograd.grad(loss, (a, b, x), retain_graph=True),
                        strict=True,
                    ):
                        close(computed, actual)
                if i == 5:
                    close(result[0], a)
                    close(result[1], b)
                    close(final, loss)
                    break
                opt.zero_grad()
                loss.backward()
                opt.step()
            total += 1
            if bits:
                assert extra[0] == packed(codes, bits)
                close(extra[1], scales)
                close(extra[2], weight)
                shadow = w.clone().requires_grad_()
                opt = torch.optim.SGD([shadow], lr=0.04, momentum=0.8, foreach=False)
                for i in range(5):
                    q = symmetric(shadow.detach(), bits)[2]
                    ste = q + (shadow - shadow.detach())
                    loss = cross_entropy(x.detach() @ ste.T, labels)
                    opt.zero_grad()
                    loss.backward()
                    if i == 0:
                        close(extra[3], shadow.grad)
                    opt.step()
                close(extra[4], shadow)
                quantized += 1

    for dtype, tol in [(torch.float32, 3e-5), (torch.float64, 3e-11)]:
        check_precision(dtype, tol)
    print(f"{total} adapter and {quantized} surrogate runs matched PyTorch after five steps")
    print(f"{quantized} model and 4 boundary matrices matched independent codes and bytes exactly")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with TemporaryDirectory() as temp:
        compare(parser.parse_args().binary.resolve(), Path(temp) / "adapters.ebo")
