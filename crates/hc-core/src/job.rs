//! How a long job says how far it is, and how it is stopped, without every
//! function on the way passing that along: the one who starts the job
//! watches its thread, and the loops deep inside call [`step`].

use std::cell::RefCell;
use std::rc::Rc;

use crate::{Error, Progress, Result};

type Watch = Rc<dyn Fn(Progress) -> bool>;

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Puts the earlier watcher back, also when the job panics.
struct Back(Option<Watch>);

impl Drop for Back {
    fn drop(&mut self) {
        WATCH.set(self.0.take());
    }
}

/// Does `work` on this thread; `watch` hears of its progress and answers
/// `false` to stop it.
pub fn watched<T>(watch: impl Fn(Progress) -> bool + 'static, work: impl FnOnce() -> T) -> T {
    let _back = Back(WATCH.replace(Some(Rc::new(watch))));
    work()
}

/// `done` of `total` pages (files, pictures) are finished.
/// [`Error::Cancelled`] when the job should stop here.
pub fn step(done: usize, total: usize) -> Result<()> {
    let watch = WATCH.with_borrow(Clone::clone);
    let progress = Progress {
        done: done as u64,
        total: Some(total as u64),
    };
    match watch {
        Some(watch) if !watch(progress) => Err(Error::Cancelled),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_watched_job_tells_and_stops() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let ears = heard.clone();
        let job = || (0..10).try_for_each(|i| step(i, 10));
        let end = watched(
            move |p| {
                ears.borrow_mut().push(p.done);
                p.done < 3
            },
            job,
        );
        assert!(matches!(end, Err(Error::Cancelled)));
        assert_eq!(*heard.borrow(), [0, 1, 2, 3]);
        // Nobody listens any more.
        assert!(job().is_ok());
        assert_eq!(heard.borrow().len(), 4);
    }
}
