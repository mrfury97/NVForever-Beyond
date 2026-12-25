//! Engine queues that scripts fill and nothing takes from yet: kept to the newest
//! [`MAX_QUEUED`] asks, the oldest dropped first, so a script calling every frame does not
//! grow them for the whole session [design: #9206].

/// The most asks kept in each such queue [design].
pub const MAX_QUEUED: usize = 64;

/// Pushes `x` at the back of `q`, first dropping the oldest entries so that `q` holds at
/// most [`MAX_QUEUED`].
pub fn push_bounded<T>(q: &mut Vec<T>, x: T) {
    if q.len() >= MAX_QUEUED {
        q.drain(..=q.len() - MAX_QUEUED);
    }
    q.push(x);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest() {
        let mut q = Vec::new();
        for i in 0..1000 {
            push_bounded(&mut q, i);
        }
        assert_eq!(q.len(), MAX_QUEUED);
        assert_eq!(q, (1000 - MAX_QUEUED..1000).collect::<Vec<_>>());
    }
}
