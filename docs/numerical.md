# Numerical linear algebra

Run `ebo run --checked examples/training/solve.ebo`. The [worked example](../examples/training/solve.ebo) uses a full-rank system and a second system with infinitely many solutions.

```ebo
A = Float64[[4, 1], [1, 3]].
b = Float64[1, 2].
x = solve(A, b).
diagnostics = solveReport(A, b).
residual = norm(A @ x - b).
```

The solution is close to `[1/11,7/11]`. `solve(constraint)` retains the [exact solver](solving.md) semantics. The two-argument form requires a square dense matrix of full numerical rank. For a rectangular or singular problem use `leastSquares(A,b)`. Among the minimizers it chooses the minimum Euclidean norm in the retained singular subspace. The right-hand side can be a vector or a matrix with multiple columns. Match input dtypes.

## Decompositions

| Expression | Result | Check |
| --- | --- | --- |
| `qr(A)` | `[Q,R]` with thin Q and upper trapezoidal R | `Q @ R` reconstructs A |
| `svd(A)` | `[U,s,Vt]`, descending singular values, thin factors | `U @ diag(s) @ Vt` reconstructs A |
| `eigen(A)` | `[w,Q]` for real symmetric A, eigenvalues ascending | `A @ Q` agrees with `Q @ diag(w)` |
| `cholesky(A)` | Lower triangular L for a symmetric positive definite matrix | `L @ transpose(L)` reconstructs A |
| `pinv(A)` | Moore–Penrose inverse after thresholding | Check both reconstruction and both projector symmetries |
| `rank(A)` | Number of singular values strictly above cutoff | Zero matrix has rank zero |

The CPU implementation uses nalgebra in Float64 and rounds numerical outputs to the input Float32 or Float64 precision. Symmetry is exact after matching axes. Sign flips of eigenvectors or paired singular vectors are equivalent. A repeated eigenvalue permits a different basis of the same subspace.

The SVD path scales by maximum absolute entry, checks thin-factor orthogonality and reconstruction and retries with a transposed problem or adjusted iteration threshold if those checks fail. The internal acceptance threshold is `64 * epsilon64 * max(rows, columns)` per entry of the normalized problem. Decomposition failures are diagnostics. This guards against silent numerical failures observed in repeated-column examples. It supplies a numerical check, with no exact proof or guarantee of a small forward error for an ill-conditioned system.

## Precision, keys and limits

- `rcond` on `solve`, `solveReport`, `leastSquares`, `rank` and `pinv` sets the relative singular value cutoff. The default is `max(rows,columns) * epsilon(input dtype)`. The absolute cutoff is `rcond * largest singular value`. A smaller threshold admits weaker directions and can amplify noise. Use a value in [0,1).
- `solveReport(A,b)` reports rank, shape, cutoff, condition number (null when rank deficient), uniqueness and the Frobenius residual of the rounded least-squares solution. The relative residual divides by `norm(A)*norm(x)+norm(b)`, with zero for the all-zero case. A strong residual alone cannot prove uniqueness.
- `@` handles vectors, matrices and broadcast batches. `transpose(x)` swaps the last two axes and `transpose(x,i,j)` selects a pair. `diag` expands a vector. `sum`, `mean`, `square`, `norm`, `onesLike` and `zerosLike` support dense real inputs. Use [axis keys](order.md) to align a right-hand side with observations. Solution coordinates inherit the column keys. Missing keys, incompatible scope or dtype, nonfinite inputs and shape mismatches fail.
- Reference arrays are bounded to rank 64 and by the memory limit. Factorizations require nonempty matrices and limit `m*n*min(m,n)` to 134,217,728. The specialized [Transformer path](transformers.md) continues to handle larger FP32 inference kernels.

## Reproduction

```sh
cargo test --locked -p ebo-cli --test numerical
cargo build --locked -p ebo-cli
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo numerical
```

The [NumPy comparison](../conformance/oracle/README.md) checks 24 systems, including wide, tall, singular and one-dimensional inputs. It compares invariant identities and residuals at fixed tolerances. The [Rust tests](../crates/ebo-cli/tests/numerical.rs) also exercise ill-conditioning, dtype drift, keyed reordering and failure diagnostics.
