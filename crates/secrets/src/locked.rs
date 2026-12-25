//! Memory for the unlocked private key: a page of its own that the OS is
//! asked to keep out of swap and, on Linux, out of core dumps.
//!
//! Both are best effort. When the OS refuses, the key is held all the same:
//! a vault that cannot be unlocked would be worse than one that may be
//! swapped. Copies the curve arithmetic makes on the stack are not covered.

use std::alloc::{alloc, dealloc, handle_alloc_error, Layout};
use std::ops::Deref;
use std::ptr::NonNull;

use x25519_dalek::StaticSecret;
use zeroize::Zeroizing;

/// The vault's private key in a locked page; wiped before the page is
/// unlocked and freed.
pub(crate) struct LockedKey {
    key: NonNull<StaticSecret>,
    /// Whole pages, page-aligned, so that locking and unlocking them touches
    /// no other allocation.
    layout: Layout,
    locked: bool,
}

// SAFETY: `LockedKey` owns its allocation as a `Box` would, and gives out
// only shared references to the key.
unsafe impl Send for LockedKey {}
// SAFETY: as above; nothing is mutated through `&LockedKey`.
unsafe impl Sync for LockedKey {}

impl LockedKey {
    pub(crate) fn new(bytes: &Zeroizing<[u8; 32]>) -> Self {
        Self::with_lock(bytes, os::lock)
    }

    fn with_lock(bytes: &Zeroizing<[u8; 32]>, lock: fn(*mut u8, usize) -> bool) -> Self {
        let page = os::page_size().max(align_of::<StaticSecret>());
        let layout = Layout::from_size_align(size_of::<StaticSecret>(), page)
            .expect("a page size is a power of two")
            .pad_to_align();
        // SAFETY: the layout is at least one page, never zero-sized.
        let raw = unsafe { alloc(layout) };
        let Some(key) = NonNull::new(raw.cast::<StaticSecret>()) else {
            handle_alloc_error(layout);
        };
        // Lock before the key is written, so it is never in an unlocked page.
        let locked = lock(raw, layout.size());
        os::exclude_from_dumps(raw, layout.size());
        // SAFETY: `key` is freshly allocated, large and aligned enough.
        unsafe { key.write(StaticSecret::from(**bytes)) };
        Self {
            key,
            layout,
            locked,
        }
    }
}

impl Deref for LockedKey {
    type Target = StaticSecret;

    fn deref(&self) -> &StaticSecret {
        // SAFETY: initialised in `with_lock` and valid until `drop`.
        unsafe { self.key.as_ref() }
    }
}

impl Drop for LockedKey {
    fn drop(&mut self) {
        let raw = self.key.as_ptr().cast::<u8>();
        // SAFETY: the key is initialised and not used again; dropping a
        // `StaticSecret` wipes it. The page then goes back to the allocator
        // as it came, with the layout it was allocated with.
        unsafe {
            self.key.drop_in_place();
            os::include_in_dumps(raw, self.layout.size());
            if self.locked {
                os::unlock(raw, self.layout.size());
            }
            dealloc(raw, self.layout);
        }
    }
}

#[cfg(unix)]
mod os {
    pub(super) fn page_size() -> usize {
        // SAFETY: `sysconf` only reads a system constant.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(size)
            .ok()
            .filter(|s| s.is_power_of_two())
            .unwrap_or(4096)
    }

    pub(super) fn lock(page: *mut u8, len: usize) -> bool {
        // SAFETY: `mlock` does not change the contents, and fails on a bad range.
        unsafe { libc::mlock(page.cast(), len) == 0 }
    }

    pub(super) fn unlock(page: *mut u8, len: usize) {
        // SAFETY: as for `mlock`.
        unsafe { libc::munlock(page.cast(), len) };
    }

    #[cfg(target_os = "linux")]
    pub(super) fn exclude_from_dumps(page: *mut u8, len: usize) {
        // SAFETY: this advice only flags the mapping; the contents stay.
        unsafe { libc::madvise(page.cast(), len, libc::MADV_DONTDUMP) };
    }

    #[cfg(target_os = "linux")]
    pub(super) fn include_in_dumps(page: *mut u8, len: usize) {
        // SAFETY: as for `MADV_DONTDUMP`, which it undoes.
        unsafe { libc::madvise(page.cast(), len, libc::MADV_DODUMP) };
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn exclude_from_dumps(_page: *mut u8, _len: usize) {}

    #[cfg(not(target_os = "linux"))]
    pub(super) fn include_in_dumps(_page: *mut u8, _len: usize) {}
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::System::Memory::{VirtualLock, VirtualUnlock};
    use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

    pub(super) fn page_size() -> usize {
        // SAFETY: `SYSTEM_INFO` is plain data that `GetSystemInfo` fills in.
        let info = unsafe {
            let mut info: SYSTEM_INFO = std::mem::zeroed();
            GetSystemInfo(&mut info);
            info
        };
        info.dwPageSize as usize
    }

    pub(super) fn lock(page: *mut u8, len: usize) -> bool {
        // SAFETY: `VirtualLock` does not change the contents, and fails on a
        // bad range.
        unsafe { VirtualLock(page.cast(), len) != 0 }
    }

    pub(super) fn unlock(page: *mut u8, len: usize) {
        // SAFETY: as for `VirtualLock`.
        unsafe { VirtualUnlock(page.cast(), len) };
    }

    pub(super) fn exclude_from_dumps(_page: *mut u8, _len: usize) {}

    pub(super) fn include_in_dumps(_page: *mut u8, _len: usize) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_has_pages_of_its_own() {
        let key = LockedKey::new(&Zeroizing::new([7; 32]));
        assert_eq!(key.as_bytes(), &[7; 32]);
        assert_eq!(key.key.as_ptr() as usize % os::page_size(), 0);
        assert_eq!(key.layout.size() % os::page_size(), 0);
    }

    #[test]
    fn refused_lock_still_holds_the_key() {
        let key = LockedKey::with_lock(&Zeroizing::new([7; 32]), |_, _| false);
        assert!(!key.locked);
        assert_eq!(key.as_bytes(), &[7; 32]);
    }

    /// The kernel's own view of the page: `lo` is locked, `dd` is left out
    /// of core dumps.
    #[cfg(target_os = "linux")]
    #[test]
    fn page_is_locked_and_left_out_of_dumps() {
        let key = LockedKey::new(&Zeroizing::new([7; 32]));
        let addr = key.key.as_ptr() as usize;
        let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap();
        let mut inside = false;
        let flags = smaps
            .lines()
            .find_map(|line| {
                let range = line.split(' ').next().and_then(|r| r.split_once('-'));
                if let Some((start, end)) = range {
                    if let (Ok(start), Ok(end)) = (
                        usize::from_str_radix(start, 16),
                        usize::from_str_radix(end, 16),
                    ) {
                        inside = (start..end).contains(&addr);
                    }
                }
                line.strip_prefix("VmFlags:").filter(|_| inside)
            })
            .unwrap();
        let flags: Vec<&str> = flags.split_whitespace().collect();
        assert!(flags.contains(&"dd"), "{flags:?}");
        // Where locked memory is not allowed (`ulimit -l 0`) the lock is refused.
        assert_eq!(flags.contains(&"lo"), key.locked, "{flags:?}");
    }
}
