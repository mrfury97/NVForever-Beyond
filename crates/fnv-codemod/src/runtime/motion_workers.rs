//! Parallel motion instances (docs/design/code-mods-0.4-animation.md §5.4,
//! §19). A mod that declares `motion-workers = K` in `[limits]` (its
//! instances keep no per-actor state: that travels in the state blobs) gets
//! up to K motion instances, capped by the player's Motion instances setting. A call
//! with two actors or more is split between them in contiguous runs, each
//! run on its own thread at once; results, keys and rig commands come back
//! in actor order. Each instance is its own owner (`OwnerScope::worker`):
//! a worker that traps is dropped alone and the main instance goes on.

/// The most motion instances a mod runs.
pub const MAX_MOTION_WORKERS: usize = 4;

/// Split `n` items into at most `parts` contiguous runs of nearly equal
/// size: each run's start and end.
pub fn split(n: usize, parts: usize) -> Vec<(usize, usize)> {
    let parts = parts.clamp(1, n.max(1));
    let (base, extra) = (n / parts, n % parts);
    let mut out = Vec::with_capacity(parts);
    let mut start = 0;
    for i in 0..parts {
        let len = base + usize::from(i < extra);
        out.push((start, start + len));
        start += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_are_contiguous_and_balanced() {
        assert_eq!(split(5, 2), vec![(0, 3), (3, 5)]);
        assert_eq!(split(2, 4), vec![(0, 1), (1, 2)], "no empty runs");
        assert_eq!(split(0, 3), vec![(0, 0)]);
        assert_eq!(split(7, 3), vec![(0, 3), (3, 5), (5, 7)]);
    }
}
