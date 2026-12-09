//! A language for one thread.
//!
//! The process's language ([`crate::set_language`]) is shared by every thread,
//! and `cargo test` runs a crate's tests on threads of one process: a test that
//! switched it to draw Chinese drew Chinese into the tests beside it too. A
//! test that needs another language sets it here instead, for its own thread,
//! and the tests on the other threads keep English.

use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Translation;

/// A thread's languages are numbered apart from the process's — with the top
/// bit set, which the process's count never reaches — so a cache shared by
/// all threads and keyed by [`crate::language_generation`] (the menu bar's)
/// never takes one for the other: each thread finds it built in another
/// language and builds it again in its own.
const THREAD_GENERATION: u64 = 1 << 63;
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(0);

struct Language {
    translation: &'static dyn Translation,
    code: String,
    generation: u64,
}

thread_local! {
    static CURRENT: RefCell<Option<Language>> = const { RefCell::new(None) };
}

pub(crate) fn translation() -> Option<&'static dyn Translation> {
    CURRENT.with(|current| current.borrow().as_ref().map(|l| l.translation))
}

pub(crate) fn code() -> Option<String> {
    CURRENT.with(|current| current.borrow().as_ref().map(|l| l.code.clone()))
}

pub(crate) fn generation() -> Option<u64> {
    CURRENT.with(|current| current.borrow().as_ref().map(|l| l.generation))
}

/// Puts the calling thread on `lang` until the returned guard is dropped,
/// leaving every other thread on the process's language. Meant for tests:
/// the application switches with [`crate::set_language`].
pub fn use_language_on_this_thread(lang: &str) -> anyhow::Result<ThreadLanguage> {
    let translation: &'static dyn Translation =
        Box::leak(Box::new(crate::runtime::RuntimeTranslation::new(lang)?));
    let language = Language {
        translation,
        code: lang.to_string(),
        generation: THREAD_GENERATION | NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
    };
    let previous = CURRENT.with(|current| current.replace(Some(language)));
    Ok(ThreadLanguage {
        previous,
        _not_send: PhantomData,
    })
}

/// The thread's language while it lives; dropping it, a panic included,
/// gives the thread back the language it had before.
#[must_use = "the thread goes back to its language when this is dropped"]
pub struct ThreadLanguage {
    previous: Option<Language>,
    // Dropped on another thread it would put that one back instead.
    _not_send: PhantomData<*const ()>,
}

impl Drop for ThreadLanguage {
    fn drop(&mut self) {
        let previous = self.previous.take();
        CURRENT.with(|current| *current.borrow_mut() = previous);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The language set on one thread is that thread's: another thread
    /// running at the same time keeps the process's, and the guard puts the
    /// thread back when it drops.
    #[test]
    fn a_language_set_on_a_thread_stays_on_it() {
        let english = crate::t().menu_projects().to_string();
        let _zh = use_language_on_this_thread("zh").unwrap();
        let chinese = crate::t().menu_projects().to_string();
        assert_ne!(chinese, english);
        assert_eq!(crate::current_language(), "zh");

        let elsewhere = std::thread::spawn(|| crate::t().menu_projects().to_string())
            .join()
            .unwrap();
        assert_eq!(elsewhere, english, "another thread keeps the process's");

        {
            let _ru = use_language_on_this_thread("ru").unwrap();
            assert_ne!(crate::t().menu_projects(), chinese);
        }
        assert_eq!(crate::t().menu_projects(), chinese, "nested guards unwind");
        drop(_zh);
        assert_eq!(crate::t().menu_projects(), english);
    }

    /// A cache keyed by the generation is rebuilt for the thread's language
    /// and back: the two never share a number.
    #[test]
    fn a_threads_generation_differs_from_the_processs() {
        let process = crate::language_generation();
        let guard = use_language_on_this_thread("ru").unwrap();
        let thread = crate::language_generation();
        assert_ne!(thread, process);
        assert!(thread & THREAD_GENERATION != 0);
        drop(guard);
        assert_eq!(crate::language_generation(), process);
    }
}
