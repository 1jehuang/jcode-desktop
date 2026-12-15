//! Stable dependency tiers, independent of worker activity and context size.
use std::collections::VecDeque;

/// Input indices are prerequisites (including the coordinator). Keep malformed
/// or cyclic snapshots visible on a final row rather than losing workers.
pub fn tiers(inputs: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut outputs = vec![Vec::new(); inputs.len()];
    let mut remaining = vec![0; inputs.len()];
    for (child, parents) in inputs.iter().enumerate() {
        for &parent in parents {
            if let Some(edges) = outputs.get_mut(parent) {
                edges.push(child);
                remaining[child] += 1;
            }
        }
    }
    let mut ready: VecDeque<_> = (0..inputs.len()).filter(|&i| remaining[i] == 0).collect();
    let mut rows = vec![];
    while !ready.is_empty() {
        let mut row: Vec<_> = ready.drain(..).collect();
        row.sort_unstable();
        for &i in &row {
            for &next in &outputs[i] {
                remaining[next] -= 1;
                if remaining[next] == 0 {
                    ready.push_back(next);
                }
            }
        }
        rows.push(row);
    }
    let blocked: Vec<_> = (0..inputs.len()).filter(|&i| remaining[i] > 0).collect();
    if !blocked.is_empty() {
        rows.push(blocked);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_workers_then_join() {
        assert_eq!(
            tiers(&[vec![], vec![0], vec![0], vec![0, 1, 2]]),
            vec![vec![0], vec![1, 2], vec![3]]
        );
    }
    #[test]
    fn stale_edges_and_cycles_keep_every_worker() {
        assert_eq!(
            tiers(&[vec![8], vec![2], vec![1]]),
            vec![vec![0], vec![1, 2]]
        );
    }
}
