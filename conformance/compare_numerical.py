"""Compare Ebo's checked CPU solvers with NumPy. Bases are non-unique."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np


def compare(binary: Path, path: Path) -> None:
    rng = np.random.default_rng(251226)
    cases = 0

    def check_precision(precision, tol):
        nonlocal cases
        dtype = "Float32" if precision == np.float32 else "Float64"

        def literal(x: np.ndarray) -> str:
            return dtype + json.dumps(x.tolist())

        def close(actual, expected):
            np.testing.assert_allclose(actual, expected, rtol=tol, atol=tol, equal_nan=False)

        for m, n in [(1, 1), (2, 4), (6, 3), (3, 3), (4, 1), (1, 5)]:
            for deficient in [False, True]:
                a = rng.normal(size=(m, n)).astype(precision)
                if deficient:
                    a[-1] = a[0] if m > 1 else 0
                    a[:, -1] = a[:, 0] if n > 1 else 0
                b = rng.normal(size=(m, 2)).astype(precision)
                # A separate positive definite system with a known symmetry contract.
                c = (a @ a.T + np.eye(m)).astype(precision)
                path.write_text(
                    f"""A = {literal(a)}. b = {literal(b)}. C = {literal(c)}.
                    parts = svd(A). factors = qr(A). eig = eigen(C).
                    test = [rank(A),toList(pinv(A)),toList(leastSquares(A,b)),
                            toList(parts[0]),toList(parts[1]),toList(parts[2]),
                            toList(factors[0]),toList(factors[1]),
                            toList(eig[0]),toList(eig[1]),toList(cholesky(C)),
                            toList(solve(C,b))].""",
                    encoding="utf-8",
                )
                raw = subprocess.check_output(
                    [binary, "run", "--checked", "--json", "--select", "test", path]
                )
                values = json.loads(raw)["values"]["test"]
                rank, pinv, x, u, s, vt, q, r, w, vectors, lower, solution = map(np.array, values)
                rcond = np.finfo(precision).eps * max(m, n)
                assert rank == np.linalg.matrix_rank(a)
                close(pinv, np.linalg.pinv(a, rcond=rcond))
                close(x, np.linalg.lstsq(a, b, rcond=rcond)[0])
                close(s, np.linalg.svd(a, compute_uv=False))
                close((u * s) @ vt, a)
                close(u.T @ u, np.eye(min(m, n)))
                close(vt @ vt.T, np.eye(min(m, n)))
                close(q @ r, a)
                close(q.T @ q, np.eye(min(m, n)))
                close(np.tril(r, -1), np.zeros_like(r))
                close(w, np.linalg.eigvalsh(c))
                close(c @ vectors, vectors * w)
                close(lower, np.linalg.cholesky(c))
                close(solution, np.linalg.solve(c, b))
                cases += 1

    for precision, tol in [(np.float32, 5e-5), (np.float64, 2e-11)]:
        check_precision(precision, tol)
    print(f"{cases} Float32/Float64 systems agreed with NumPy")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with TemporaryDirectory() as temp:
        compare(parser.parse_args().binary.resolve(), Path(temp) / "solve.ebo")
