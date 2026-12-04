/// The equal spans of a shortest edit, in reverse order. Bounded by both edit
/// count and bytes compared; beyond that, colour the unmatched middle as a
/// replacement rather than stalling on two very different files.
pub(crate) fn matches<'a>(
    n: usize,
    m: usize,
    pair: impl Fn(usize, usize) -> (&'a str, &'a str),
) -> Vec<(usize, usize, usize)> {
    const MAX_EDITS: usize = 128;
    const UNREACHED: usize = usize::MAX;
    if n == 0 || m == 0 || n.abs_diff(m) > MAX_EDITS {
        return Vec::new();
    }
    let mut budget = 16_usize << 20;
    let mut trace = vec![0]; // The common prefix is already set aside.
    for d in 1..=MAX_EDITS {
        let row = d * (d - 1) / 2;
        for j in 0..=d {
            let Some((start, _)) = step(&trace[row..row + d], j, n, m) else {
                trace.push(UNREACHED);
                continue;
            };
            let (mut x, mut y) = (start, start + d - 2 * j);
            while x < n && y < m {
                let (a, b) = pair(x, y);
                let size = if a.len() == b.len() { a.len() } else { 0 };
                let Some(left) = budget.checked_sub(size + 1) else { return Vec::new() };
                budget = left;
                if a != b {
                    break;
                }
                x += 1;
                y += 1;
            }
            trace.push(x);
            if (x, y) == (n, m) {
                let mut spans = Vec::new();
                for d in (1..=d).rev() {
                    let row = d * (d - 1) / 2;
                    let j = (x + d - y) / 2;
                    let (start, removed) = step(&trace[row..row + d], j, n, m).expect("search followed this path");
                    let other = start + d - 2 * j;
                    if x > start {
                        spans.push((start, other, x - start));
                    }
                    (x, y) = if removed { (start - 1, other) } else { (start, other - 1) };
                }
                return spans;
            }
        }
    }
    Vec::new()
}

/// Start of one Myers diagonal, taking the predecessor that consumed the most old rows.
fn step(previous: &[usize], j: usize, n: usize, m: usize) -> Option<(usize, bool)> {
    let removed = j.checked_sub(1).and_then(|i| previous.get(i)).filter(|&&x| x < n).map(|x| x + 1);
    let added = previous
        .get(j)
        .copied()
        .filter(|&x| x != usize::MAX && (x + previous.len() - 1).checked_sub(2 * j).is_some_and(|y| y < m));
    match (removed, added) {
        (Some(x), Some(y)) if y > x => Some((y, false)),
        (Some(x), _) => Some((x, true)),
        (None, Some(x)) => Some((x, false)),
        (None, None) => None,
    }
}
