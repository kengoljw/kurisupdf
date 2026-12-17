//! 文本层：把每页的"字符 + 包围盒"抽出来存一份。
//!
//! 为什么要自己存：pdfium 的 `page.text()` 每次都会重新解析整页文本（`FPDFText_LoadPage`），
//! 密集图纸一页就是几百毫秒。抽一次、存下来，之后搜索就是**纯字符串匹配**，不碰 pdfium、
//! 不需要全局锁、不占渲染线程——50 页全文搜索"首次数秒、后续 <100ms"就是这么来的。
//!
//! 本模块只做纯数据 + 纯函数（不依赖 pdfium），所以能 `cargo test --lib` 直接测。
//! 抽取（`PdfPageText` → `PageText`）在 `search.rs` 里做，那里才碰 pdfium。
//!
//! 匹配本身走 `str::find`（两路算法，线性），不再逐字符双重循环；
//! 不区分大小写时把整页折成小写是 O(页字符数) 的活，所以折好的副本可以缓存复用
//! （`PageText::fold` → `FoldedText` → `PageText::search_in`）。

/// 一页的文本层。`chars` 和 `boxes` 下标对齐。
#[derive(Clone, Debug, Default)]
pub struct PageText {
    /// 按定义顺序排好的字符（无法映射到 Unicode 的记 U+FFFD）
    pub chars: String,
    /// 每个字符的包围盒，`[left, top, right, bottom]`（pdfium 的 PDF 点，y 向上）。
    /// 没有盒子的字符（装饰/无字形）记全 `NaN`，搜索时会跳过。
    pub boxes: Vec<[f32; 4]>,
}

/// `PageText::chars` 的小写副本，与 `chars` **逐字符**对应（长度也相同）。
///
/// 只能由 `PageText::fold` 造出：它绑定了「跟哪一页对应」这个前提，
/// `search_in` 拿它当 `chars` 用，所以不能让调用方随手拼一个字符串进来。
#[derive(Clone, Debug)]
pub struct FoldedText(String);

/// 每个字符取 `to_lowercase()` 的第一个字符。
///
/// 不能用 `str::to_lowercase()` 替代：那是全长映射（`'İ'` → 2 个字符），
/// 会破坏「字符下标 == 盒子下标」的对齐；本函数是 1:1 映射，与原实现一致。
fn fold_chars(s: &str) -> String {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// 在 `hay` 里按非重叠顺序找 `needle`，每处把 `[ci, ci + n)` 的盒子并成一个。
///
/// 字节定位用 `str::find`：`hay` 与 `needle` 都是合法 UTF-8，UTF-8 自同步，
/// 命中位置一定落在字符边界上，所以字节位移与原来的逐字符扫描等价。
fn scan(hay: &str, needle: &str, boxes: &[[f32; 4]]) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let n = needle.chars().count();
    let mut from = 0usize; // 下一次扫描的字节位置（已过非重叠规则）
    let mut chars_before = 0usize; // hay[..from] 里的字符数，用来把字节位移换成字符下标
    while let Some(off) = hay[from..].find(needle) {
        let start = from + off;
        let ci = chars_before + hay[from..start].chars().count();
        // 合并 [ci, ci+n) 的盒子（跳过无盒子的字符）。
        // 注意 y 向上：top 是较大的 y（取 max），bottom 是较小的 y（取 min）。
        let mut l = f32::INFINITY;
        let mut t = f32::NEG_INFINITY;
        let mut r = f32::NEG_INFINITY;
        let mut b = f32::INFINITY;
        for k in ci..ci + n {
            if let Some(bx) = boxes.get(k) {
                if bx[0].is_finite() {
                    l = l.min(bx[0]);
                    t = t.max(bx[1]);
                    r = r.max(bx[2]);
                    b = b.min(bx[3]);
                }
            }
        }
        // 有实际盒子的才算命中（全 NaN 的匹配段不画）
        if l.is_finite() && l < r && b < t {
            out.push([l, t, r, b]);
        }
        // 非重叠（标准搜索器的行为）：下一轮从这处命中之后接着找
        from = start + needle.len();
        chars_before = ci + n;
    }
    out
}

impl PageText {
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// 造一份本页的小写副本。同一页搜多次时把它存下来交给 `search_in`，
    /// 每轮搜索就不必重折整页。
    pub fn fold(&self) -> FoldedText {
        FoldedText(fold_chars(&self.chars))
    }

    /// 在页内找 `q` 的所有出现，返回每处的**合并包围盒**（`[left, top, right, bottom]`）。
    ///
    /// 命中跨越多行时合并盒会跨行——高亮时整块涂上去，行为可预期。
    /// 纯字符串操作，不调 pdfium。
    pub fn search(&self, q: &str, case_insensitive: bool) -> Vec<[f32; 4]> {
        self.search_in(q, case_insensitive, None)
    }

    /// 与 `search` 完全等价；`folded` 传 `self.fold()` 的结果可省掉整页折叠。
    ///
    /// `folded` 为 `None` 或 `case_insensitive` 为假时行为与 `search` 相同。
    pub fn search_in(
        &self,
        q: &str,
        case_insensitive: bool,
        folded: Option<&FoldedText>,
    ) -> Vec<[f32; 4]> {
        let q = q.trim();
        if q.is_empty() || self.chars.is_empty() {
            return Vec::new();
        }
        if !case_insensitive {
            return scan(self.chars.as_str(), q, &self.boxes);
        }
        let needle = fold_chars(q);
        let own;
        let hay: &str = match folded {
            Some(f) => f.0.as_str(),
            None => {
                own = fold_chars(&self.chars);
                own.as_str()
            }
        };
        scan(hay, &needle, &self.boxes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一页：字符 + 对齐的盒子。
    fn page(chars: &str, boxes: &[[f32; 4]]) -> PageText {
        PageText {
            chars: chars.into(),
            boxes: boxes.to_vec(),
        }
    }

    fn box_(l: f32, t: f32, r: f32, b: f32) -> [f32; 4] {
        [l, t, r, b]
    }

    /// 一页里逐字符铺盒子，方便测匹配位置。
    fn page_spread(chars: &str) -> PageText {
        let boxes = chars
            .chars()
            .enumerate()
            .map(|(i, _)| {
                let x = i as f32;
                box_(x, 1.0, x + 1.0, 0.0)
            })
            .collect::<Vec<_>>();
        page(chars, &boxes)
    }

    #[test]
    fn finds_single_occurrence_with_union_box() {
        //  "AB C" 每字符一个盒子
        let p = page(
            "ABC",
            &[
                box_(0.0, 10.0, 2.0, 8.0),
                box_(2.0, 10.0, 4.0, 8.0),
                box_(4.0, 10.0, 6.0, 8.0),
            ],
        );
        let hits = p.search("BC", false);
        assert_eq!(hits.len(), 1);
        // 合并 B(2..4) 和 C(4..6)
        assert_eq!(hits[0], box_(2.0, 10.0, 6.0, 8.0));
    }

    #[test]
    fn multiple_occurrences_all_found() {
        let p = page(
            "aaa bba aac",
            &(0..9)
                .map(|i| box_(i as f32 * 3.0, 1.0, i as f32 * 3.0 + 3.0, -1.0))
                .collect::<Vec<_>>(),
        );
        let hits = p.search("aa", false);
        assert_eq!(hits.len(), 2, "两个 'aa' 都要找出来（非重叠）");
    }

    #[test]
    fn case_insensitive_matches_but_exact_does_not() {
        let p = page(
            "HeLLo world",
            &(0..11)
                .map(|i| box_(i as f32, 1.0, i as f32 + 1.0, 0.0))
                .collect::<Vec<_>>(),
        );
        assert_eq!(p.search("hello", true).len(), 1);
        assert_eq!(p.search("hello", false).len(), 0);
        assert_eq!(p.search("HELLO", true).len(), 1);
    }

    #[test]
    fn no_box_matches_are_skipped() {
        // 两个字符都没有盒子（NaN）：匹配到也不该产生命中
        let nan = [f32::NAN; 4];
        let p = page("xx", &[nan, nan]);
        assert!(p.search("xx", false).is_empty());
        // 一个有盒一个没有：用有的那个
        let p2 = page("xy", &[box_(1.0, 1.0, 2.0, 0.0), nan]);
        let h = p2.search("xy", false);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0], box_(1.0, 1.0, 2.0, 0.0));
    }

    #[test]
    fn empty_or_overlong_query_returns_nothing() {
        let p = page("abc", &[box_(0.0, 0.0, 1.0, -1.0); 3]);
        assert!(p.search("", false).is_empty());
        assert!(p.search("    ", false).is_empty());
        assert!(p.search("abcdef", false).is_empty());
    }

    #[test]
    fn union_spans_lines_when_match_wraps() {
        // "a" 在上行(y 高)，"b" 在下行：合并盒应跨两行
        let p = page(
            "ab",
            &[
                box_(0.0, 20.0, 1.0, 18.0), // 上行：top=20（大 y），bottom=18
                box_(0.0, 2.0, 1.0, 0.0),   // 下行：top=2，bottom=0
            ],
        );
        let h = p.search("ab", false);
        assert_eq!(h.len(), 1);
        // 合并盒跨两行：top 取较大的 y（20），bottom 取较小的 y（0）
        assert_eq!(h[0], box_(0.0, 20.0, 1.0, 0.0));
    }

    #[test]
    fn non_overlapping_hits_do_not_overlap_each_other() {
        // "aaaa" 里找 "aa"：按非重叠规则只有 2 处（[0,2) 与 [2,4)），不是 3 处
        let p = page_spread("aaaa");
        let h = p.search("aa", false);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0], box_(0.0, 1.0, 2.0, 0.0));
        assert_eq!(h[1], box_(2.0, 1.0, 4.0, 0.0));
    }

    #[test]
    fn multibyte_chars_keep_box_index_alignment() {
        // 中文字符一个占 3 字节：命中位置必须按字符下标算，不能按字节
        let p = page_spread("图纸编号A-01说明");
        let h = p.search("A-01", false);
        assert_eq!(h.len(), 1);
        // "图纸编号" 4 个字符 → 起点盒子 x = 4.0，跨度 4 个字符
        assert_eq!(h[0], box_(4.0, 1.0, 8.0, 0.0));
    }

    #[test]
    fn folded_search_matches_unfolded_result() {
        // 缓存路径（fold + search_in）必须与现折路径逐字节一致
        for (text, q) in [
            ("HeLLo world", "hello"),
            ("图纸编号 A-01 平面图 a-01", "A-01"),
            ("Straße STRASSE", "strasse"),
            ("İstanbul istanbul", "istanbul"),
        ] {
            let p = page_spread(text);
            let f = p.fold();
            assert_eq!(p.search_in(q, true, Some(&f)), p.search(q, true));
            assert_eq!(p.search_in(q, false, Some(&f)), p.search(q, false));
        }
    }

    #[test]
    fn lowercase_is_one_to_one_per_char() {
        // 原实现的折叠：每个字符取 to_lowercase 的第一个字符。
        // 'İ' 全长映射是 2 个字符，这里只取 1 个，所以不会被当成 "i̇"。
        assert_eq!(fold_chars("İA"), "ia");
    }
}
