//! Opt-in CPU FastRP for the topology-only GDS 2.24.0 profile.

/// Embed outgoing CSR rows in local order using the original node IDs for seeding.
/// Each edge (including duplicates and loops) counts once in the degree. Omit
/// weights for unit edges. Coefficients begin at hop one (GDS default [0,1,1]),
/// with self influence separate. Default self weight and strength are zero.
///
/// Limits cover three dense f32 buffers (including the returned row-major
/// output) and logical work units for validation, initial cells and each
/// hop's row and edge cells. ID uniqueness is checked in temporary storage
/// before allocating those buffers. Caller-owned slices are excluded.
#[allow(clippy::too_many_arguments)]
pub fn embed(
    offsets: &[u64],
    targets: &[u32],
    weights: Option<&[f64]>,
    original_ids: &[u64],
    seed: u64,
    width: usize,
    coefficients: &[f32],
    self_weight: f32,
    strength: f32,
    max_bytes: usize,
    max_work: usize,
) -> Result<Vec<f32>, String> {
    let n = original_ids.len();
    let m = targets.len();
    let hops = coefficients.len();
    if n == 0
        || width == 0
        || hops == 0
        || offsets.len() != n + 1
        || offsets.first() != Some(&0)
        || offsets.last() != Some(&(m as u64))
        || weights.is_some_and(|w| w.len() != m)
    {
        return Err("invalid FastRP dimensions or CSR shape".into());
    }
    let overflow = "FastRP size overflow";
    let cells = n.checked_mul(width).ok_or(overflow)?;
    let bytes = cells
        .checked_mul(3 * std::mem::size_of::<f32>())
        .ok_or(overflow)?;
    let validation = n
        .checked_mul(n.ilog2() as usize + 2)
        .and_then(|v| v.checked_add(m))
        .ok_or(overflow)?;
    let work = n
        .checked_add(m)
        .and_then(|v| v.checked_mul(width))
        .and_then(|v| v.checked_add(1))
        .and_then(|v| v.checked_mul(hops))
        .and_then(|v| v.checked_add(cells))
        .and_then(|v| v.checked_add(validation))
        .ok_or(overflow)?;
    if bytes > max_bytes || work > max_work {
        return Err("FastRP budget exceeded".into());
    }
    if offsets.windows(2).any(|p| p[0] > p[1]) || targets.iter().any(|&j| j as usize >= n) {
        return Err("invalid FastRP adjacency".into());
    }
    if !self_weight.is_finite()
        || !strength.is_finite()
        || coefficients.iter().any(|c| !c.is_finite())
        || weights.is_some_and(|w| w.iter().any(|&x| !(x as f32).is_finite()))
    {
        return Err("non-finite FastRP parameter or weight".into());
    }
    let mut ids = Vec::new();
    ids.try_reserve_exact(n).map_err(|e| e.to_string())?;
    ids.extend_from_slice(original_ids);
    ids.sort_unstable();
    if ids.windows(2).any(|p| p[0] == p[1]) {
        return Err("duplicate FastRP original ID".into());
    }
    drop(ids);

    let block = || -> Result<Vec<f32>, String> {
        let mut values = Vec::new();
        values.try_reserve_exact(cells).map_err(|e| e.to_string())?;
        values.resize(cells, 0.);
        Ok(values)
    };
    let mut state = block()?;
    let mut next = block()?;
    let mut out = block()?;
    let improved = words(seed).next().unwrap();
    for (i, &id) in original_ids.iter().enumerate() {
        let mut rng = words(improved ^ id);
        let degree = (offsets[i + 1] - offsets[i]).max(1);
        let scale =
            (degree as f64).powf(strength as f64) as f32 * 3f32.sqrt() / (width as f32).sqrt();
        if !scale.is_finite() {
            return Err("FastRP degree scaling overflow".into());
        }
        let row = &mut state[i * width..(i + 1) * width];
        for x in row.iter_mut() {
            // Java nextDouble takes 26 high bits followed by 27 high bits.
            let draw = (((rng.next().unwrap() >> 38) << 27) + (rng.next().unwrap() >> 37)) as f64
                / ((1u64 << 53) as f64);
            *x = if draw < 1. / 6. {
                scale
            } else if draw < 1. / 3. {
                -scale
            } else {
                0.
            };
        }
        add(&mut out[i * width..(i + 1) * width], row, self_weight)?;
    }
    for &coefficient in coefficients {
        for (i, row) in next.chunks_exact_mut(width).enumerate() {
            row.fill(0.);
            let edges = offsets[i] as usize..offsets[i + 1] as usize;
            let scale = (edges.len().max(1) as f32).recip();
            for e in edges {
                let start = targets[e] as usize * width;
                let weight = weights.map_or(1., |w| w[e] as f32);
                for (a, x) in row.iter_mut().zip(&state[start..start + width]) {
                    *a += weight * x;
                }
            }
            for x in row.iter_mut() {
                *x *= scale;
            }
            add(&mut out[i * width..(i + 1) * width], row, coefficient)?;
        }
        std::mem::swap(&mut state, &mut next);
    }
    Ok(out)
}

fn add(out: &mut [f32], row: &[f32], coefficient: f32) -> Result<(), String> {
    let norm = row.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !norm.is_finite() {
        return Err("FastRP norm overflow".into());
    }
    if norm > 0. {
        let factor = coefficient * norm.recip();
        for (y, x) in out.iter_mut().zip(row) {
            *y += factor * x;
            if !y.is_finite() {
                return Err("FastRP contribution overflow".into());
            }
        }
    }
    Ok(())
}

// GDS HighQualityRandom warms up three times, reseeding v and then w.
fn words(seed: u64) -> impl Iterator<Item = u64> {
    let mut v = 4101842887655102017u64;
    let mut w = 1u64;
    let mut u = seed ^ v;
    (0u64..)
        .map(move |i| {
            u = u
                .wrapping_mul(2862933555777941757)
                .wrapping_add(7046029254386353087);
            v ^= v >> 17;
            v ^= v << 31;
            v ^= v >> 8;
            w = w.wrapping_mul(4294957665).wrapping_add(w >> 32);
            let mut x = u ^ (u << 21);
            x ^= x >> 35;
            x ^= x << 4;
            let result = x.wrapping_add(v) ^ w;
            if i == 0 {
                v = u;
            } else if i == 1 {
                w = v;
            }
            result
        })
        .skip(3)
}
