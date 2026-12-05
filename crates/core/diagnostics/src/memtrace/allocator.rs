use super::*;

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering};

// ---------------------------------------------------------------------------
// Backend allocator selection
// ---------------------------------------------------------------------------
// macOS: jemalloc — its macOS backend aggressively munmaps freed segments,
//        keeping RSS close to the true live allocation size.
// Other platforms (Linux, Windows): mimalloc — excellent performance and
//        low fragmentation, with acceptable RSS behaviour on those OSes.
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
use tikv_jemallocator::Jemalloc;

#[cfg(target_os = "macos")]
const BACKEND: Jemalloc = Jemalloc;

#[cfg(not(target_os = "macos"))]
use mimalloc::MiMalloc;

#[cfg(not(target_os = "macos"))]
const BACKEND: MiMalloc = MiMalloc;

#[repr(C, align(16))]
struct Header {
    tag: u8,
    _pad: [u8; 7],
    user_size: usize,
    user_align: usize,
}

pub(crate) const HEADER_SIZE: usize = std::mem::size_of::<Header>();
pub(crate) const OFFSET_BACKUP_SIZE: usize = std::mem::size_of::<usize>();

/// Round `n` up to the next multiple of `align`.
/// `align` must be a power of two and non-zero.
pub(crate) const fn round_up(n: usize, align: usize) -> usize {
    debug_assert!(align > 0 && align.is_power_of_two());
    (n + align - 1) & !(align - 1)
}

/// Compute the offset from the base allocation pointer to the user pointer.
/// The user pointer will satisfy the requested `user_align`, and there is
/// room for both the `Header` at the base and an offset-backup word just
/// before the user pointer.
pub(crate) const fn user_offset(user_align: usize) -> usize {
    round_up(HEADER_SIZE + OFFSET_BACKUP_SIZE, user_align)
}

pub(crate) static COUNTERS: [AtomicIsize; AllocTag::COUNT] = [
    AtomicIsize::new(0),
    AtomicIsize::new(0),
    AtomicIsize::new(0),
    AtomicIsize::new(0),
    AtomicIsize::new(0),
    AtomicIsize::new(0),
];

thread_local! {
    static CURRENT_TAG: Cell<AllocTag> = const { Cell::new(AllocTag::Other) };
}

pub(crate) fn current_tag() -> AllocTag {
    CURRENT_TAG.with(|c| c.get())
}

/// Run `f` with the current thread's allocation tag set to `tag`.
/// The previous tag is restored when `f` returns.
pub fn with_tag<T>(tag: AllocTag, f: impl FnOnce() -> T) -> T {
    CURRENT_TAG.with(|c| {
        let old = c.get();
        c.set(tag);
        let fn_output = f();
        c.set(old);
        fn_output
    })
}

/// Hint to the backend allocator to purge free pages back to the OS.
/// Call after a batch of large allocations is dropped (e.g. after MIDI
/// parsing completes) to reduce RSS without affecting future allocations.
#[cfg(target_os = "macos")]
pub fn purge_free_pages() {
    // jemalloc: force immediate decay of dirty/muzzy pages via mallctl.
    // 遍历所有 arena 进行 purge，否则只清理 arena 0 效果有限。
    use tikv_jemalloc_ctl::{arenas, epoch, raw};
    let _ = epoch::advance();
    if let Ok(narenas) = arenas::narenas::read() {
        for i in 0..narenas {
            let name = format!("arena.{}.purge\0", i);
            // SAFETY: mallctl 的 `arena.<i>.purge` 要求名字以 NUL 结尾、值指针指向
            // 可写的 `size_t`。名字按固定格式拼出并以 `\0` 结尾；macOS 只有 64 位，
            // `size_t` 与 `u64` 等宽。
            unsafe {
                let _ = raw::write(name.as_bytes(), &mut 0u64);
            }
        }
    }
}

/// Hint to the backend allocator to purge free pages back to the OS.
/// Call after a batch of large allocations is dropped (e.g. after MIDI
/// parsing completes) to reduce RSS without affecting future allocations.
#[cfg(not(target_os = "macos"))]
pub fn purge_free_pages() {
    // mimalloc: direct FFI call to mi_collect.
    // SAFETY: 符号由 mimalloc 在链接期提供，签名与 `void mi_collect(bool)` 一致；
    // 参数是纯值类型，不涉及指针所有权。
    unsafe extern "C" {
        fn mi_collect(force: bool);
    }
    // SAFETY: 同上——符号已链接，参数为纯值。
    unsafe { mi_collect(true) };
}

// SAFETY: 所有方法都遵守 `GlobalAlloc` 契约：
// - `alloc` 失败返回空指针，成功返回可被 `dealloc` 还原的基址；
// - `dealloc` 只接受本分配器返回且未释放的指针；
// - `realloc` 在新分配失败时保留原分配不变。
unsafe impl GlobalAlloc for TaggedAlloc {
    // SAFETY: 契约同 `GlobalAlloc::alloc`——返回空指针或可被 `dealloc` 还原的基址。
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let tag = current_tag() as u8;
        let user_size = layout.size();
        let user_align = layout.align();
        let offset = user_offset(user_align);

        let combined_size = offset.saturating_add(user_size);
        let header_align = std::mem::align_of::<Header>();
        let combined_align = header_align.max(user_align);

        let combined = match Layout::from_size_align(combined_size, combined_align) {
            Ok(l) => l,
            Err(_) => return std::ptr::null_mut(),
        };

        // SAFETY: `combined` 已由 `Layout::from_size_align` 校验（非零大小、
        // 合法对齐），满足后端分配器的布局契约。
        let ptr = unsafe { BACKEND.alloc(combined) };
        if ptr.is_null() {
            return std::ptr::null_mut();
        }

        let header = ptr as *mut Header;
        // SAFETY: `ptr` 非空且实际分配了 `offset + user_size` 字节；`offset >=
        // HEADER_SIZE`，且 `combined_align >= align_of::<Header>()`，因此
        // `*mut Header` 有效、对齐且不越界。
        unsafe {
            (*header).tag = tag;
            (*header).user_size = user_size;
            (*header).user_align = user_align;
        }

        // Store the offset just before the user pointer so dealloc can locate
        // the header without needing to know the original alignment.
        // SAFETY: `offset >= HEADER_SIZE + OFFSET_BACKUP_SIZE`，偏移落在 header
        // 与用户区之间，仍在同一次分配内。
        let offset_backup_ptr = unsafe { ptr.add(offset - OFFSET_BACKUP_SIZE) as *mut usize };
        // SAFETY: 指针由上一步算出，位于本分配内且对齐 `usize`。
        unsafe {
            *offset_backup_ptr = offset;
        }

        COUNTERS[tag as usize].fetch_add(user_size as isize, Ordering::Relaxed);

        // SAFETY: `offset + user_size` 已分配，用户指针落在分配范围内。
        unsafe { ptr.add(offset) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
        // SAFETY: `GlobalAlloc::dealloc` 契约保证 `ptr` 由本分配器返回且未释放；
        // 偏移备份字由 `alloc` 写在用户指针之前。
        let offset = unsafe { *(ptr.sub(OFFSET_BACKUP_SIZE) as *const usize) };
        // SAFETY: `offset` 是分配时记录的基址偏移，`ptr - offset` 仍是同一块分配。
        let header_ptr = unsafe { ptr.sub(offset) as *mut Header };
        // SAFETY: `alloc` 已在基址写入并初始化 Header；引用生命周期不超过本次调用。
        let header = unsafe { &*header_ptr };
        let tag = header.tag as usize;
        let user_size = header.user_size;
        let user_align = header.user_align;

        COUNTERS[tag].fetch_sub(user_size as isize, Ordering::Relaxed);

        let combined_size = offset.saturating_add(user_size);
        let header_align = std::mem::align_of::<Header>();
        let combined_align = header_align.max(user_align);
        // SAFETY: `combined_size/align` 由分配时写入的 header 字段重建，与
        // `alloc` 传给后端的布局完全一致，当时已通过 `from_size_align` 校验。
        let combined = unsafe { Layout::from_size_align_unchecked(combined_size, combined_align) };
        // SAFETY: `header_ptr` 是后端分配返回的基址，布局与分配时一致。
        unsafe { BACKEND.dealloc(header_ptr as *mut u8, combined) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_layout = match Layout::from_size_align(new_size, layout.align()) {
            Ok(l) => l,
            Err(_) => return std::ptr::null_mut(),
        };
        // SAFETY: `new_layout` 已验证；调用自身 `alloc`，契约同 `alloc`。
        let new_ptr = unsafe { self.alloc(new_layout) };
        if !new_ptr.is_null() {
            let copy_size = layout.size().min(new_size);
            // SAFETY: `ptr` 有效且至少有 `layout.size()` 字节；`new_ptr` 是另一次
            // 分配（不重叠），复制 `min(old, new)` 字节后按原布局释放旧块。
            unsafe {
                std::ptr::copy_nonoverlapping(ptr, new_ptr, copy_size);
                self.dealloc(ptr, layout);
            }
        }
        new_ptr
    }

    // SAFETY: 契约同 `GlobalAlloc::alloc_zeroed`——返回零初始化内存或空指针。
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: 契约同 `alloc`；调用方传入的 `layout` 由 `GlobalAlloc` 契约保证有效。
        let ptr = unsafe { self.alloc(layout) };
        if !ptr.is_null() {
            // SAFETY: `ptr` 非空且至少 `layout.size()` 字节可写。
            unsafe { std::ptr::write_bytes(ptr, 0, layout.size()) };
        }
        ptr
    }
}
