//! Work spread over the cores. Results come back in the order of the input, so
//! the output never depends on how many threads there were.
use std::sync::atomic::{AtomicUsize, Ordering};

/// More than this and starting the threads costs more than they save.
const THREADS: usize = 16;

/// `f(0..n)`, handed out `step` at a time.
pub(crate) fn map<T: Send>(n: usize, step: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let cores = std::thread::available_parallelism().map_or(1, |c| c.get());
    let threads = cores.min(THREADS).min(n.div_ceil(step));
    if threads < 2 {
        return (0..n).map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let from = next.fetch_add(step, Ordering::Relaxed);
            if from >= n {
                return done;
            }
            done.push((from, (from..n.min(from + step)).map(&f).collect::<Vec<T>>()));
        }
    };
    let mut parts = std::thread::scope(|s| {
        let others: Vec<_> = (1..threads).map(|_| s.spawn(&work)).collect();
        let mut parts = work();
        for t in others {
            parts.extend(t.join().expect("a worker thread panicked"));
        }
        parts
    });
    parts.sort_unstable_by_key(|p| p.0);
    parts.into_iter().flat_map(|p| p.1).collect()
}
