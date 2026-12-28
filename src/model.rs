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
            names_utf16: Vec::with_capacity(entries * 20),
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

    #[inline(always)]
    pub fn push(&mut self, name: &[u16], size: u64, modified: i64, attrs: u32) {
        if !show_hidden_enabled() && (attrs & FILE_ATTRIBUTE_HIDDEN) != 0 {
            return;
        }
        let offset = self.names_utf16.len() as u32;
        let len = name.len().min(u16::MAX as usize) as u16;
        self.names_utf16.extend_from_slice(&name[..len as usize]);

        let mut ext_off = len;
        if (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 && len > 1 {
            let mut i = len as usize;
            while i > 1 {
                i -= 1;
                if name[i] == b'.' as u16 {
                    ext_off = (i + 1) as u16;
                    break;
                }
            }
        }

        let idx = self.spans.len() as u32;
        self.spans.push(NameSpan {
            offset,
            len,
            ext_off,
        });
        self.sizes.push(size);
        self.modified.push(modified);
        self.attrs.push(attrs);
        self.view.push(idx);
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

    #[inline(always)]
    pub fn ext_of(&self, idx: u32) -> &[u16] {
        let s = unsafe { *self.spans.get_unchecked(idx as usize) };
        let start = s.offset as usize + s.ext_off as usize;
        let end = s.offset as usize + s.len as usize;
        unsafe { self.names_utf16.get_unchecked(start..end) }
    }

    #[inline(always)]
    pub fn is_dir(&self, idx: u32) -> bool {
        (unsafe { *self.attrs.get_unchecked(idx as usize) } & FILE_ATTRIBUTE_DIRECTORY) != 0
    }

    pub fn reset_view(&mut self) {
        self.view.clear();
        self.view.extend(0..self.spans.len() as u32);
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
        };

        let ord = if ascending { primary } else { primary.reverse() };
        if ord == Ordering::Equal && key != SortKey::Name {
            cmp_utf16_ascii_ci(self.name_of(a), self.name_of(b))
        } else {
            ord
        }
    }

    pub fn sort_view(&mut self, key: SortKey, ascending: bool) {
        let mut view = std::mem::take(&mut self.view);
        view.sort_unstable_by(|&a, &b| self.cmp_entries(a, b, key, ascending));
        self.view = view;
    }

    pub fn sort_view_parallel(&mut self, key: SortKey, ascending: bool) {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(8);

        if self.view.len() < 16_384 || threads <= 1 {
            self.sort_view(key, ascending);
            return;
        }

        let mut view = std::mem::take(&mut self.view);
        let n = view.len();
        let chunk_size = (n + threads - 1) / threads;

        std::thread::scope(|s| {
            let listing: &DirListing = self;
            for chunk in view.chunks_mut(chunk_size) {
                s.spawn(move || {
                    chunk.sort_unstable_by(|&a, &b| listing.cmp_entries(a, b, key, ascending));
                });
            }
        });

        let mut scratch = vec![0u32; n];
        let mut run = chunk_size;
        let mut src_is_view = true;

        while run < n {
            let (src, dst) = if src_is_view {
                (view.as_slice(), scratch.as_mut_slice())
            } else {
                (scratch.as_slice(), view.as_mut_slice())
            };

            let mut start = 0;
            while start < n {
                let mid = (start + run).min(n);
                let end = (start + 2 * run).min(n);
                merge_two(
                    &src[start..mid],
                    &src[mid..end],
                    &mut dst[start..end],
                    |a, b| self.cmp_entries(a, b, key, ascending),
                );
                start = end;
            }

            run *= 2;
            src_is_view = !src_is_view;
        }

        self.view = if src_is_view { view } else { scratch };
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
    if (b'A' as u16..=b'Z' as u16).contains(&c) {
        c + 32
    } else {
        c
    }
}

#[inline(always)]
fn cmp_utf16_ascii_ci(a: &[u16], b: &[u16]) -> Ordering {
    let min_len = a.len().min(b.len());
    for i in 0..min_len {
        let ca = fold_u16(unsafe { *a.get_unchecked(i) });
        let cb = fold_u16(unsafe { *b.get_unchecked(i) });
        if ca != cb {
            return ca.cmp(&cb);
        }
    }
    a.len().cmp(&b.len())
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

#[inline]
fn merge_two<F: Fn(u32, u32) -> Ordering>(left: &[u32], right: &[u32], out: &mut [u32], cmp: F) {
    let (mut i, mut j, mut k) = (0, 0, 0);
    while i < left.len() && j < right.len() {
        if cmp(left[i], right[j]) != Ordering::Greater {
            out[k] = left[i];
            i += 1;
        } else {
            out[k] = right[j];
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



