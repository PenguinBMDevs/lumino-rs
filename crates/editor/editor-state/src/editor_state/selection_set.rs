//! 选中索引集合：稠密整数位图
//!
//! 键为**当前轨音符索引**（`0..轨道音符数`，局部稠密整数域）。曾用恒等哈希
//! `HashSet`：顺序插入快，但存在致命退化——**索引 ≥ 表容量时**（部分选中/大轨道），
//! 恒等哈希的桶索引 = `index & mask` 与既有连续满桶前缀别名，开放探测要扫过整段
//! 前缀才能确认「不存在」。实测 19.2M 轨道 / 3M 选中做一次全轨成员判断耗时
//! **150 秒**（复制路径逐音符 `contains` → 整条复制链路冻结 160s）。
//!
//! 位图方案在全部维度严格更优：
//! - `insert/contains/remove` 恒 O(1)，与索引量级无关（无哈希退化）；
//! - 顺序写位缓存友好：2.8M 插入实测 ~7ms（恒等哈希 ~13ms）；
//! - 内存 = 轨道长度/8 字节：19.2M 音符 = 2.4MB（3M 选中哈希表 ~48MB）；
//! - `iter()` 天然**升序（轨道序）**，消除哈希任意序输出（Domino/JSON 剪贴板
//!   载荷顺序随之确定）。

/// 选中音符索引位图集合
#[derive(Clone, Default, Eq)]
pub struct SelectionSet {
    /// 位图字（每字 64 位，位 `i` 表示索引 `i` 被选中）
    words: Vec<u64>,
    /// 已选中的索引个数（与置位数保持一致）
    len: usize,
    /// 变更版本号：集合内容每次成功变更后严格递增（重复插入等无变更操作不递增）。
    /// 供上层以 O(1) 指纹检测选区变化（事件列表同步等），避免每帧枚举位图。
    revision: u64,
}

/// 相等语义只看选中内容（位图 + 计数），不看变更版本号：
/// 版本号是派生观测值，两个内容相同的集合不应因历史操作次数不同而判异。
impl PartialEq for SelectionSet {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.words == other.words
    }
}

impl SelectionSet {
    /// 空集合
    pub fn new() -> Self {
        Self::default()
    }

    /// 当前变更版本号（内容无变化时保持不变；见类型字段说明）。
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 版本号 +1（包裹递增，溢出仅在 2^64 次变更后，实践中不可达）。
    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// 把版本号对齐到 `previous` 之后（`previous.revision + 1`）。
    ///
    /// 供「本地新建集合再整表赋值」的调用点使用（框选重建）：本地集合的
    /// 版本号从 0 起算、与被替换集合的累积值无关，直接赋值会让版本号
    /// 回退甚至与旧值撞车，上层 O(1) 指纹检测会漏报变化。
    pub fn adopt_revision_after(&mut self, previous: &SelectionSet) {
        self.revision = previous.revision.wrapping_add(1);
    }

    /// 确保位图覆盖 `bits` 位（翻倍增长，摊还 O(1)）
    #[inline]
    fn ensure_bits(&mut self, bits: usize) {
        let words = bits.div_ceil(64);
        if words > self.words.len() {
            let target = words.max(self.words.len() * 2).max(4);
            self.words.resize(target, 0);
        }
    }

    /// 插入索引，返回是否为新增（已存在返回 false）
    #[inline]
    pub fn insert(&mut self, index: usize) -> bool {
        self.ensure_bits(index + 1);
        let mask = 1u64 << (index & 63);
        let word = &mut self.words[index >> 6];
        if *word & mask != 0 {
            return false;
        }
        *word |= mask;
        self.len += 1;
        self.bump_revision();
        true
    }

    /// 移除索引，返回是否存在（不存在返回 false）
    #[inline]
    pub fn remove(&mut self, index: &usize) -> bool {
        let index = *index;
        let Some(word) = self.words.get_mut(index >> 6) else {
            return false;
        };
        let mask = 1u64 << (index & 63);
        if *word & mask == 0 {
            return false;
        }
        *word &= !mask;
        self.len -= 1;
        self.bump_revision();
        true
    }

    /// 索引是否被选中（越界返回 false）
    #[inline]
    pub fn contains(&self, index: &usize) -> bool {
        let index = *index;
        self.words
            .get(index >> 6)
            .is_some_and(|word| word & (1u64 << (index & 63)) != 0)
    }

    /// 清空集合（保留位图容量，供同轨连续框选复用）
    pub fn clear(&mut self) {
        if self.len == 0 {
            return;
        }
        self.words.fill(0);
        self.len = 0;
        self.bump_revision();
    }

    /// 已选中索引个数
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    /// 是否为空
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 位图容量（位；等价旧 `HashSet::capacity` 的容量语义，调试/监控用）
    #[inline]
    pub fn capacity(&self) -> usize {
        self.words.len() * 64
    }

    /// 预留至少可覆盖 `len + additional` 位的位图空间（避免插入期反复扩容）
    pub fn reserve(&mut self, additional: usize) {
        self.ensure_bits(self.len.saturating_add(additional));
    }

    /// 升序迭代选中索引（轨道序）
    pub fn iter(&self) -> SelectionSetIter<'_> {
        SelectionSetIter {
            words: &self.words,
            word_idx: 0,
            cur: 0,
            base: 0,
        }
    }

    /// 按位图字扫描连续置位区间，返回升序 `(起始索引, 长度)`。
    ///
    /// 不逐位调用 `iter()`：整字全 0 直接跳过、整字全 1 推一个 64 位段，
    /// 混合字用 `trailing_zeros` 成段提取。复杂度 O(位图字数 + 连续段数)，
    /// 全选 2000W 音符从逐位 2000W 次循环降为约 31W 字扫描。
    pub fn contiguous_runs(&self) -> Vec<(usize, usize)> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut push_run = |start: usize, len: usize| {
            if let Some(last) = runs.last_mut()
                && last.0 + last.1 == start
            {
                last.1 += len;
                return;
            }
            runs.push((start, len));
        };
        for (word_idx, &word) in self.words.iter().enumerate() {
            if word == 0 {
                continue;
            }
            let base = word_idx * 64;
            if word == u64::MAX {
                push_run(base, 64);
                continue;
            }
            let mut bits = word;
            let mut offset = 0usize;
            while bits != 0 {
                let zeros = bits.trailing_zeros() as usize;
                offset += zeros;
                bits >>= zeros;
                // 低位连续 1 的个数（bits != u64::MAX，故 < 64，移位安全）
                let ones = (!bits).trailing_zeros() as usize;
                push_run(base + offset, ones);
                offset += ones;
                if offset >= 64 {
                    break;
                }
                bits >>= ones;
            }
        }
        runs
    }

    /// 批量置位连续索引区间 `[start, start + len)`。
    ///
    /// 按 64 位字批量写入，返回本次新增置位数；用于大规模粘贴后一次性设置
    /// 20M 级连续选区（逐位 `insert` 会有数千万次边界/计数开销）。
    pub fn insert_range(&mut self, start: usize, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        let Some(end) = start.checked_add(len) else {
            return 0;
        };
        self.ensure_bits(end);
        let start_word = start >> 6;
        let end_word = (end - 1) >> 6;
        let mut added = 0usize;
        for (word_index, word) in self
            .words
            .iter_mut()
            .enumerate()
            .take(end_word + 1)
            .skip(start_word)
        {
            let word_base = word_index * 64;
            let lo = start.saturating_sub(word_base);
            let hi = (end - word_base).min(64);
            if hi <= lo {
                continue;
            }
            let mask = if lo == 0 && hi == 64 {
                u64::MAX
            } else {
                ((1u64 << (hi - lo)) - 1) << lo
            };
            let old = *word;
            let newly_set = mask & !old;
            added += newly_set.count_ones() as usize;
            *word = old | mask;
        }
        self.len += added;
        if added > 0 {
            self.bump_revision();
        }
        added
    }

    /// 批量插入
    pub fn extend<I: IntoIterator<Item = usize>>(&mut self, iter: I) {
        for i in iter {
            self.insert(i);
        }
    }

    /// 保留满足条件的索引（用于选中集过滤）
    pub fn retain<F: FnMut(&usize) -> bool>(&mut self, mut f: F) {
        let mut removed = 0usize;
        for word_idx in 0..self.words.len() {
            let mut word = self.words[word_idx];
            while word != 0 {
                let bit = word.trailing_zeros() as usize;
                word &= word - 1;
                let index = word_idx * 64 + bit;
                if !f(&index) {
                    self.words[word_idx] &= !(1u64 << bit);
                    removed += 1;
                }
            }
        }
        self.len -= removed;
        if removed > 0 {
            self.bump_revision();
        }
    }
}

/// 升序位图迭代器
pub struct SelectionSetIter<'a> {
    words: &'a [u64],
    word_idx: usize,
    cur: u64,
    base: usize,
}

impl Iterator for SelectionSetIter<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        loop {
            if self.cur != 0 {
                let bit = self.cur.trailing_zeros() as usize;
                self.cur &= self.cur - 1;
                return Some(self.base + bit);
            }
            if self.word_idx >= self.words.len() {
                return None;
            }
            self.base = self.word_idx * 64;
            self.cur = self.words[self.word_idx];
            self.word_idx += 1;
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        // 剩余位数上界（不精确统计置位数，避免 O(N) 预扫描）
        let remaining_bits =
            (self.words.len() - self.word_idx) * 64 + self.cur.count_ones() as usize;
        (0, Some(remaining_bits))
    }
}

impl std::iter::FusedIterator for SelectionSetIter<'_> {}

impl FromIterator<usize> for SelectionSet {
    fn from_iter<T: IntoIterator<Item = usize>>(iter: T) -> Self {
        let mut set = Self::new();
        set.extend(iter);
        set
    }
}

impl<'a> IntoIterator for &'a SelectionSet {
    type Item = usize;
    type IntoIter = SelectionSetIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl std::fmt::Debug for SelectionSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectionSet")
            .field("len", &self.len)
            .field("capacity_bits", &(self.words.len() * 64))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_insert_contains_remove_dense() {
        let mut set = SelectionSet::default();
        for i in 0..1000usize {
            assert!(set.insert(i), "首次插入应返回 true");
        }
        assert_eq!(set.len(), 1000);
        for i in 0..1000usize {
            assert!(set.contains(&i), "已插入索引应命中");
        }
        assert!(!set.contains(&1000));
        assert!(set.remove(&500));
        assert!(!set.contains(&500));
        assert_eq!(set.len(), 999);
        assert!(set.insert(500), "删除后可重新插入");
        assert!(set.contains(&500));
    }

    #[test]
    fn test_sparse_large_indices_are_cheap_and_correct() {
        // 稀疏大索引（旧恒等哈希的退化场景）：位图 O(1)，且越界判断安全
        let mut set = SelectionSet::default();
        for &i in &[0usize, 1, 1 << 22, (1 << 22) + 1, 1 << 30] {
            assert!(set.insert(i));
        }
        for &i in &[0usize, 1, 1 << 22, (1 << 22) + 1, 1 << 30] {
            assert!(set.contains(&i));
        }
        assert_eq!(set.len(), 5);
        assert!(!set.contains(&2));
        assert!(!set.contains(&((1 << 22) + 2)));
    }

    #[test]
    fn test_iter_ascending_and_clear_reuse() {
        let mut set = SelectionSet::default();
        set.extend((0..10_000usize).filter(|i| i % 2 == 0));
        assert_eq!(set.len(), 5000);
        let seen: Vec<usize> = set.iter().collect();
        assert_eq!(
            seen,
            (0..10_000usize).filter(|i| i % 2 == 0).collect::<Vec<_>>(),
            "位图迭代必须升序（轨道序）"
        );
        let capacity = set.capacity();
        set.clear();
        assert!(set.is_empty());
        set.extend((0..10_000usize).filter(|i| i % 2 == 0));
        assert_eq!(set.len(), 5000);
        assert!(set.capacity() >= capacity, "clear 后容量应复用不缩水");
    }

    #[test]
    fn test_revision_bumps_only_on_actual_change() {
        let mut set = SelectionSet::default();
        let base = set.revision();
        assert!(set.insert(3));
        assert_eq!(set.revision(), base + 1, "成功插入应递增版本号");
        assert!(!set.insert(3), "重复插入应返回 false");
        assert_eq!(set.revision(), base + 1, "无变更操作不得递增版本号");
        assert!(!set.remove(&99), "移除不存在索引应返回 false");
        assert_eq!(set.revision(), base + 1);
        assert!(set.remove(&3));
        assert_eq!(set.revision(), base + 2);
        set.clear();
        assert_eq!(set.revision(), base + 2, "空集合 clear 无变更，不得递增");
        assert_eq!(set.insert_range(10, 4), 4);
        assert_eq!(set.revision(), base + 3, "批量置位有新增应递增一次");
        assert_eq!(set.insert_range(10, 4), 0);
        assert_eq!(set.revision(), base + 3, "批量置位全已存在不得递增");
        set.retain(|&i| i < 11);
        assert_eq!(set.revision(), base + 4, "retain 移除元素应递增");
        set.retain(|&i| i < 100);
        assert_eq!(set.revision(), base + 4, "retain 无移除不得递增");
        // 整表赋值对齐：新集合版本号必须严格大于被替换集合
        let previous = set.clone();
        let mut rebuilt = SelectionSet::default();
        rebuilt.extend([42usize, 43]);
        rebuilt.adopt_revision_after(&previous);
        assert!(rebuilt.revision() > previous.revision());
        // 相等语义只看内容：同内容不同版本号仍相等
        let mut same: SelectionSet = previous.iter().collect();
        same.adopt_revision_after(&previous);
        assert_eq!(same, previous);
        assert_ne!(same.revision(), previous.revision());
    }

    #[test]
    fn test_retain_and_from_iter() {
        let set: SelectionSet = [1usize, 5, 9, 100].into_iter().collect();
        assert_eq!(set.len(), 4);
        let mut set = set;
        set.retain(|&i| i >= 5);
        assert_eq!(set.iter().collect::<Vec<_>>(), vec![5, 9, 100]);
    }

    #[test]
    fn test_contiguous_runs_empty_and_full_across_words() {
        let empty = SelectionSet::new();
        assert!(empty.contiguous_runs().is_empty());

        let mut set = SelectionSet::new();
        set.extend(0..260);
        assert_eq!(set.contiguous_runs(), vec![(0, 260)]);

        // 整字全 1 与跨字连续段必须合并为一段
        let mut set = SelectionSet::new();
        set.extend(60..200);
        assert_eq!(set.contiguous_runs(), vec![(60, 140)]);
    }

    #[test]
    fn test_contiguous_runs_boundary_bit_patterns() {
        let mut set = SelectionSet::new();
        // 63/64 跨字相邻 + 127/128 跨字相邻，应各自合并
        for i in [0usize, 1, 2, 63, 64, 65, 66, 127, 128, 200] {
            set.insert(i);
        }
        assert_eq!(
            set.contiguous_runs(),
            vec![(0, 3), (63, 4), (127, 2), (200, 1)]
        );
    }

    #[test]
    fn test_contiguous_runs_matches_iter_on_sparse_pattern() {
        let mut set = SelectionSet::new();
        let mut seed: u64 = 0x1234_5678;
        for i in 0..2_000usize {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            if seed >> 60 < 3 {
                set.insert(i);
            }
        }
        // 参照：逐位迭代合并
        let mut expected: Vec<(usize, usize)> = Vec::new();
        for i in set.iter() {
            match expected.last_mut() {
                Some(last) if last.0 + last.1 == i => last.1 += 1,
                _ => expected.push((i, 1)),
            }
        }
        assert_eq!(set.contiguous_runs(), expected);
    }

    #[test]
    fn test_insert_range_boundaries_and_idempotence() {
        let mut set = SelectionSet::new();
        // 跨字区间 [61, 190)
        assert_eq!(set.insert_range(61, 129), 129);
        assert_eq!(set.len(), 129);
        assert_eq!(set.contiguous_runs(), vec![(61, 129)]);
        for i in 61..190 {
            assert!(set.contains(&i), "区间内索引 {i} 应被选中");
        }
        assert!(!set.contains(&190));
        // 重复置位不重复计数
        assert_eq!(set.insert_range(61, 129), 0);
        assert_eq!(set.len(), 129);
        // 与既有区间部分重叠
        assert_eq!(set.insert_range(100, 100), 10);
        assert_eq!(set.len(), 139);
        assert_eq!(set.contiguous_runs(), vec![(61, 139)]);
        // 空区间无副作用
        assert_eq!(set.insert_range(1000, 0), 0);
    }
}
