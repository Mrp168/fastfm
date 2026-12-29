use std::cmp::Ordering;

pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;

static SHOW_HIDDEN_FILES: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

pub fn set_show_hidden(show: bool) {
    SHOW_HIDDEN_FILES.store(show, std::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn show_hidden_enabled() -> bool {
    SHOW_HIDDEN_FILES.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug)]
pub struct NameSpan {
    pub offset: u32,
    pub len: u16,
    #[allow(dead_code)]
    pub ext_off: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    OriginalLocation,
}

#[derive(Default)]
pub struct DirListing {
    pub names_utf16: Vec<u16>,
    pub spans: Vec<NameSpan>,
    pub sizes: Vec<u64>,
    pub modified: Vec<i64>,
    pub attrs: Vec<u32>,
    pub view: Vec<u32>,
}

impl DirListing {
    pub fn with_capacity(entries: usize) -> Self {
        Self {
            names_utf16: Vec::with_capacity(entries * 24),
            spans: Vec::with_capacity(entries),
            sizes: Vec::with_capacity(entries),
            modified: Vec::with_capacity(entries),
            attrs: Vec::with_capacity(entries),
            view: Vec::with_capacity(entries),
        }
    }

    pub fn clear(&mut self) {
        self.names_utf16.clear();
        self.spans.clear();
        self.sizes.clear();
        self.modified.clear();
        self.attrs.clear();
        self.view.clear();
    }

    /// Reserve upper-bound capacity for an entire NtQueryDirectoryFileEx chunk once.
    #[inline(always)]
    pub fn reserve_chunk(&mut self, max_entries: usize, max_u16: usize) {
        self.spans.reserve(max_entries);
        self.sizes.reserve(max_entries);
        self.modified.reserve(max_entries);
        self.attrs.reserve(max_entries);
        self.view.reserve(max_entries);
        self.names_utf16.reserve(max_u16);
    }

    /// Fast hot-path append used by Scanner after `reserve_chunk`.
    /// # Safety
    /// Caller must ensure capacity for >= 1 entry and >= `name.len()` u16s is already reserved.
    #[inline(always)]
    pub unsafe fn push_unchecked(&mut self, name: &[u16], size: u64, modified: i64, attrs: u32) {
        let n_len = self.names_utf16.len();
        let len = name.len().min(u16::MAX as usize);
        std::ptr::copy_nonoverlapping(name.as_ptr(), self.names_utf16.as_mut_ptr().add(n_len), len);
        self.names_utf16.set_len(n_len + len);

        let idx = self.spans.len();
        *self.spans.as_mut_ptr().add(idx) = NameSpan {
            offset: n_len as u32,
            len: len as u16,
            ext_off: len as u16,
        };
        *self.sizes.as_mut_ptr().add(idx) = size;
        *self.modified.as_mut_ptr().add(idx) = modified;
        *self.attrs.as_mut_ptr().add(idx) = attrs;
        *self.view.as_mut_ptr().add(idx) = idx as u32;

        let new_len = idx + 1;
        self.spans.set_len(new_len);
        self.sizes.set_len(new_len);
        self.modified.set_len(new_len);
        self.attrs.set_len(new_len);
        self.view.set_len(new_len);
    }

    #[inline(always)]
    pub fn push_scanned(&mut self, name: &[u16], size: u64, modified: i64, attrs: u32) {
        self.reserve_chunk(1, name.len());
        unsafe { self.push_unchecked(name, size, modified, attrs) };
    }

    #[inline(always)]
    pub fn push(&mut self, name: &[u16], size: u64, modified: i64, attrs: u32) {
        if !show_hidden_enabled() && (attrs & FILE_ATTRIBUTE_HIDDEN) != 0 {
            return;
        }
        self.push_scanned(name, size, modified, attrs);
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.spans.len()
    }

    #[inline(always)]
    pub fn name_of(&self, idx: u32) -> &[u16] {
        let s = unsafe { *self.spans.get_unchecked(idx as usize) };
        let start = s.offset as usize;
        let end = start + s.len as usize;
        unsafe { self.names_utf16.get_unchecked(start..end) }
    }

    #[inline]
    pub fn ext_of(&self, idx: u32) -> &[u16] {
        let name = self.name_of(idx);
        if self.is_dir(idx) || name.len() <= 1 {
            return &name[name.len()..];
        }
        let mut i = name.len();
        while i > 1 {
            i -= 1;
            if unsafe { *name.get_unchecked(i) } == b'.' as u16 {
                return unsafe { name.get_unchecked(i + 1..) };
            }
        }
        &name[name.len()..]
    }

    #[inline(always)]
    pub fn is_dir(&self, idx: u32) -> bool {
        (unsafe { *self.attrs.get_unchecked(idx as usize) } & FILE_ATTRIBUTE_DIRECTORY) != 0
    }

    pub fn reset_view(&mut self) {
        let n = self.spans.len();
        self.view.clear();
        self.view.reserve(n);
        self.view.extend(0..n as u32);
    }

    #[inline(always)]
    pub fn cmp_entries(&self, a: u32, b: u32, key: SortKey, ascending: bool) -> Ordering {
        let dir_a = self.is_dir(a);
        let dir_b = self.is_dir(b);
        if dir_a != dir_b {
            return if dir_a {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        self.cmp_within_group(a, b, key, ascending)
    }

    #[inline(always)]
    fn cmp_within_group(&self, a: u32, b: u32, key: SortKey, ascending: bool) -> Ordering {
        let primary = match key {
            SortKey::Name => cmp_utf16_ascii_ci(self.name_of(a), self.name_of(b)),
            SortKey::Size => unsafe {
                self.sizes
                    .get_unchecked(a as usize)
                    .cmp(self.sizes.get_unchecked(b as usize))
            },
            SortKey::Modified => unsafe {
                self.modified
                    .get_unchecked(a as usize)
                    .cmp(self.modified.get_unchecked(b as usize))
            },
            SortKey::OriginalLocation => cmp_utf16_ascii_ci(self.name_of(a), self.name_of(b)),
        };

        let ord = if ascending { primary } else { primary.reverse() };
        if ord == Ordering::Equal && key != SortKey::Name {
            cmp_utf16_ascii_ci(self.name_of(a), self.name_of(b))
        } else {
            ord
        }
    }

    pub fn sort_view(&mut self, key: SortKey, ascending: bool) {
        if self.view.len() <= 1 {
            return;
        }
        let mut view = std::mem::take(&mut self.view);
        if is_sorted_by(&view, |a, b| self.cmp_entries(a, b, key, ascending)) {
            self.view = view;
            return;
        }
        let split = self.partition_dirs_first(&mut view);
        let (dirs, files) = view.split_at_mut(split);
        dirs.sort_unstable_by(|&a, &b| self.cmp_within_group(a, b, key, ascending));
        files.sort_unstable_by(|&a, &b| self.cmp_within_group(a, b, key, ascending));
        self.view = view;
    }

    pub fn sort_view_by_utf16_key<'a, F>(&mut self, ascending: bool, key_fn: F)
    where
        F: Fn(u32) -> &'a [u16],
    {
        if self.view.len() <= 1 {
            return;
        }
        let mut view = std::mem::take(&mut self.view);
        let split = self.partition_dirs_first(&mut view);
        let (dirs, files) = view.split_at_mut(split);
        let cmp_pair = |&a: &u32, &b: &u32| {
            let primary = cmp_utf16_ascii_ci(key_fn(a), key_fn(b));
            let ord = if ascending { primary } else { primary.reverse() };
            if ord == Ordering::Equal {
                cmp_utf16_ascii_ci(self.name_of(a), self.name_of(b))
            } else {
                ord
            }
        };
        dirs.sort_unstable_by(cmp_pair);
        files.sort_unstable_by(cmp_pair);
        self.view = view;
    }

    pub fn sort_view_parallel(&mut self, key: SortKey, ascending: bool) {
        if self.view.len() <= 1 {
            return;
        }
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(8);

        if self.view.len() < 16_384 || threads <= 1 {
            self.sort_view(key, ascending);
            return;
        }

        let mut view = std::mem::take(&mut self.view);

        // O(n) fast-path: NTFS $I30 B-trees often return entries already sorted by Name.
        if is_sorted_by(&view, |a, b| self.cmp_entries(a, b, key, ascending)) {
            self.view = view;
            return;
        }

        let split = self.partition_dirs_first(&mut view);
        let (dirs, files) = view.split_at_mut(split);
        self.sort_group_parallel(dirs, key, ascending, threads);
        self.sort_group_parallel(files, key, ascending, threads);
        self.view = view;
    }

    /// Partition `view` in-place so all directories precede all files.
    fn partition_dirs_first(&self, view: &mut [u32]) -> usize {
        let mut left = 0usize;
        let mut right = view.len();
        while left < right {
            if self.is_dir(unsafe { *view.get_unchecked(left) }) {
                left += 1;
            } else {
                right -= 1;
                view.swap(left, right);
            }
        }
        left
    }

    fn sort_group_parallel(
        &self,
        slice: &mut [u32],
        key: SortKey,
        ascending: bool,
        threads: usize,
    ) {
        let n = slice.len();
        if n <= 1 || is_sorted_by(slice, |a, b| self.cmp_within_group(a, b, key, ascending)) {
            return;
        }
        if n < 16_384 || threads <= 1 {
            slice.sort_unstable_by(|&a, &b| self.cmp_within_group(a, b, key, ascending));
            return;
        }

        let chunk_size = (n + threads - 1) / threads;
        let cmp = |a: u32, b: u32| self.cmp_within_group(a, b, key, ascending);

        std::thread::scope(|s| {
            let cmp_ref = &cmp;
            for chunk in slice.chunks_mut(chunk_size) {
                s.spawn(move || {
                    chunk.sort_unstable_by(|&a, &b| cmp_ref(a, b));
                });
            }
        });

        let mut scratch = vec![0u32; n];
        let mut run = chunk_size;
        let mut src_is_slice = true;

        while run < n {
            if src_is_slice {
                parallel_merge_pass(slice, &mut scratch, run, &cmp);
            } else {
                parallel_merge_pass(&scratch, slice, run, &cmp);
            }
            run *= 2;
            src_is_slice = !src_is_slice;
        }

        if !src_is_slice {
            slice.copy_from_slice(&scratch);
        }
    }

    pub fn filter_view(&mut self, query: &str) {
        if query.is_empty() {
            self.reset_view();
            return;
        }
        let needle: Vec<u16> = query.encode_utf16().map(fold_u16).collect();
        let first = needle[0];
        let nlen = needle.len();

        self.view.clear();
        for idx in 0..self.spans.len() as u32 {
            let name = self.name_of(idx);
            if contains_ci_utf16(name, first, &needle, nlen) {
                self.view.push(idx);
            }
        }
    }
}

#[inline(always)]
fn fold_u16(c: u16) -> u16 {
    if c.wrapping_sub(b'A' as u16) <= 25 {
        c | 32
    } else {
        c
    }
}

#[inline(always)]
fn cmp_utf16_ascii_ci(a: &[u16], b: &[u16]) -> Ordering {
    let min_len = a.len().min(b.len());
    let mut i = 0;
    // Fast skip for common identical prefixes (4 u16s = 8 bytes at a time)
    while i + 4 <= min_len {
        let wa = unsafe { (a.as_ptr().add(i) as *const u64).read_unaligned() };
        let wb = unsafe { (b.as_ptr().add(i) as *const u64).read_unaligned() };
        if wa != wb {
            break;
        }
        i += 4;
    }
    while i < min_len {
        let ca = fold_u16(unsafe { *a.get_unchecked(i) });
        let cb = fold_u16(unsafe { *b.get_unchecked(i) });
        if ca != cb {
            return ca.cmp(&cb);
        }
        i += 1;
    }
    a.len().cmp(&b.len())
}

#[inline]
fn is_sorted_by<F: Fn(u32, u32) -> Ordering>(slice: &[u32], cmp: F) -> bool {
    let mut i = 1;
    while i < slice.len() {
        let a = unsafe { *slice.get_unchecked(i - 1) };
        let b = unsafe { *slice.get_unchecked(i) };
        if cmp(a, b) == Ordering::Greater {
            return false;
        }
        i += 1;
    }
    true
}

#[inline(always)]
fn contains_ci_utf16(haystack: &[u16], first: u16, needle: &[u16], nlen: usize) -> bool {
    if nlen > haystack.len() {
        return false;
    }
    let limit = haystack.len() - nlen;
    let mut i = 0;
    while i <= limit {
        if fold_u16(unsafe { *haystack.get_unchecked(i) }) == first {
            let mut matched = true;
            let mut j = 1;
            while j < nlen {
                if fold_u16(unsafe { *haystack.get_unchecked(i + j) })
                    != unsafe { *needle.get_unchecked(j) }
                {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn parallel_merge_pass<F: Fn(u32, u32) -> Ordering + Sync>(
    src: &[u32],
    dst: &mut [u32],
    run: usize,
    cmp: &F,
) {
    let step = run * 2;
    std::thread::scope(|s| {
        let mut src_rest = src;
        let mut dst_rest = dst;
        while !src_rest.is_empty() {
            let take = step.min(src_rest.len());
            let (s_chunk, s_next) = src_rest.split_at(take);
            let (d_chunk, d_next) = dst_rest.split_at_mut(take);
            src_rest = s_next;
            dst_rest = d_next;

            if s_chunk.len() <= run {
                d_chunk.copy_from_slice(s_chunk);
            } else {
                let (left, right) = s_chunk.split_at(run);
                s.spawn(move || merge_two_parallel(left, right, d_chunk, cmp, 2));
            }
        }
    });
}

fn merge_two_parallel<F: Fn(u32, u32) -> Ordering + Sync>(
    left: &[u32],
    right: &[u32],
    out: &mut [u32],
    cmp: &F,
    depth: usize,
) {
    if out.len() < 16_384 || depth == 0 || left.is_empty() || right.is_empty() {
        merge_two(left, right, out, cmp);
        return;
    }
    let (mid_l, mid_r) = if left.len() >= right.len() {
        let ml = left.len() / 2;
        let pivot = left[ml];
        let mr = right.partition_point(|&x| cmp(x, pivot) == Ordering::Less);
        (ml, mr)
    } else {
        let mr = right.len() / 2;
        let pivot = right[mr];
        let ml = left.partition_point(|&x| cmp(x, pivot) != Ordering::Greater);
        (ml, mr)
    };
    let (out_lo, out_hi) = out.split_at_mut(mid_l + mid_r);
    std::thread::scope(|s| {
        s.spawn(|| merge_two_parallel(&left[..mid_l], &right[..mid_r], out_lo, cmp, depth - 1));
        merge_two_parallel(&left[mid_l..], &right[mid_r..], out_hi, cmp, depth - 1);
    });
}

#[inline]
fn merge_two<F: Fn(u32, u32) -> Ordering>(left: &[u32], right: &[u32], out: &mut [u32], cmp: F) {
    let (mut i, mut j, mut k) = (0, 0, 0);
    while i < left.len() && j < right.len() {
        let lv = unsafe { *left.get_unchecked(i) };
        let rv = unsafe { *right.get_unchecked(j) };
        if cmp(lv, rv) != Ordering::Greater {
            unsafe { *out.get_unchecked_mut(k) = lv };
            i += 1;
        } else {
            unsafe { *out.get_unchecked_mut(k) = rv };
            j += 1;
        }
        k += 1;
    }
    if i < left.len() {
        out[k..].copy_from_slice(&left[i..]);
    } else if j < right.len() {
        out[k..].copy_from_slice(&right[j..]);
    }
}
