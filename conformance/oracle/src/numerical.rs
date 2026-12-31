//! Singular and eigenvectors are not unique. Verify their defining identities
//! using scalar host arithmetic and fixed NumPy spectra rather than comparing signs.
use super::*;
type Matrix = Vec<Vec<f64>>;
fn transpose(x: &Matrix) -> Matrix {
    (0..x[0].len())
        .map(|i| x.iter().map(|r| r[i]).collect())
        .collect()
}
fn product(x: &Matrix, y: &Matrix) -> Result<Matrix> {
    let cols = transpose(y);
    ensure!(x[0].len() == y.len(), "incompatible matrix product");
    Ok(x.iter()
        .map(|r| {
            cols.iter()
                .map(|c| r.iter().zip(c).map(|(a, b)| a * b).sum())
                .collect()
        })
        .collect())
}
fn scale(mut x: Matrix, y: &Value) -> Result<Matrix> {
    let factors: Vec<f64> = serde_json::from_value(y.clone())?;
    ensure!(x[0].len() == factors.len(), "wrong scale count");
    for row in &mut x {
        for (a, b) in row.iter_mut().zip(&factors) {
            *a *= b;
        }
    }
    Ok(x)
}
pub(super) fn check(tol: Tolerance, row: &Value, got: &Value) -> Result<()> {
    let want = &row["expected"];
    let a = &row["inputs"]["A"];
    let c = &row["inputs"]["C"];
    let m = a.as_array().unwrap().len();
    let n = a[0].as_array().unwrap().len();
    let k = m.min(n);
    let matrix = |x: &Value, h: usize, w: usize| -> Result<Matrix> {
        let rows: Matrix = serde_json::from_value(x.clone())?;
        ensure!(
            rows.len() == h && rows.iter().all(|row| row.len() == w),
            "wrong matrix shape, expected {h}x{w}"
        );
        Ok(rows)
    };
    ensure!(
        got.as_array().is_some_and(|v| v.len() == 12) && got[0] == want[0],
        "rank or output count mismatch"
    );
    for (i, j) in [1, 2, 4, 8, 10, 11].into_iter().enumerate() {
        tol.check(&got[j], &want[i + 1])?;
    }
    let u = matrix(&got[3], m, k)?;
    let vt = matrix(&got[5], k, n)?;
    let q = matrix(&got[6], m, k)?;
    let r = matrix(&got[7], k, n)?;
    let vectors = matrix(&got[9], m, m)?;
    let eye = json!(
        (0..k)
            .map(|i| (0..k).map(|j| usize::from(i == j)).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    );
    for v in [&u, &q, &transpose(&vt)] {
        tol.check(&json!(product(&transpose(v), v)?), &eye)?;
    }
    tol.check(&json!(product(&scale(u, &got[4])?, &vt)?), a)?;
    tol.check(&json!(product(&q, &r)?), a)?;
    for (i, line) in r.iter().enumerate() {
        for x in &line[..i] {
            tol.check(&json!(x), &json!(0))?;
        }
    }
    tol.check(
        &json!(product(&matrix(c, m, m)?, &vectors)?),
        &json!(scale(vectors, &got[8])?),
    )
}
