//! 文本层：缓存每页字符+包围盒，把搜索变纯字符串匹配，避免反复碰 pdfium。
//! 纯数据与纯函数，不依赖 pdfium；抽取在 `search.rs`。

/// 一页的文本层。`chars` 和 `boxes` 下标对齐。
#[derive(Clone, Debug, Default)]
pub struct PageText {
    /// 按定义顺序排好的字符（无法映射到 Unicode 的记 U+FFFD）
    pub chars: String,
    /// 每字符包围盒 `[left, top, right, bottom]`（PDF 点，y 向上）；无字形记 NaN。
    pub boxes: Vec<[f32; 4]>,
}

/// `PageText::chars` 的小写副本，逐字符对应（长度相同）。
/// 只能由 `PageText::fold` 构造，保证与 `chars` 对齐。
#[derive(Clone, Debug)]
pub struct FoldedText(String);

/// 每个字符取 `to_lowercase()` 的第一个字符，保证与盒子下标 1:1 对齐
/// （不能用 `str::to_lowercase()`，那是全长映射）。
fn fold_chars(s: &str) -> String {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// 在 `hay` 里按非重叠顺序找 `needle`，返回每处合并后的盒子与命中起始字符下标。
/// 用 `str::find` 按字节定位；UTF-8 自同步，命中处必在字符边界，再换成字符下标。
fn scan_positions(hay: &str, needle: &str, boxes: &[[f32; 4]]) -> Vec<([f32; 4], usize)> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let n = needle.chars().count();
    let mut from = 0usize;
    let mut chars_before = 0usize;
    while let Some(off) = hay[from..].find(needle) {
        let start = from + off;
        let ci = chars_before + hay[from..start].chars().count();
        // 合并 [ci, ci+n) 的盒子（跳过无盒子字符）；y 向上：top 取 max，bottom 取 min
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
        // 有实际盒子的才算命中
        if l.is_finite() && l < r && b < t {
            out.push(([l, t, r, b], ci));
        }
        // 非重叠：下一轮从命中之后继续
        from = start + needle.len();
        chars_before = ci + n;
    }
    out
}

/// 命中处前后各取若干字符拼成摘要，空白折叠成单个空格。
pub fn context_snippet(chars: &str, start: usize, len: usize, radius: usize) -> String {
    let all: Vec<char> = chars.chars().collect();
    if all.is_empty() {
        return String::new();
    }
    let end = start.saturating_add(len).min(all.len());
    let from = start.saturating_sub(radius);
    let to = end.saturating_add(radius).min(all.len());
    let mut out = String::new();
    if from > 0 {
        out.push('…');
    }
    let mut prev_ws = false;
    for &c in &all[from..to] {
        if c.is_whitespace() {
            if !prev_ws {
                out.push(' ');
            }
            prev_ws = true;
        } else {
            out.push(c);
            prev_ws = false;
        }
    }
    if to < all.len() {
        out.push('…');
    }
    out.trim().to_string()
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

    /// 在页内找 `q` 的所有出现，返回每处的合并包围盒 `[left, top, right, bottom]`。
    /// 纯字符串操作，不调 pdfium。
    pub fn search(&self, q: &str, case_insensitive: bool) -> Vec<[f32; 4]> {
        self.search_in(q, case_insensitive, None)
    }

    /// 与 `search` 等价；传入 `self.fold()` 的结果可省掉整页折叠。
    pub fn search_in(
        &self,
        q: &str,
        case_insensitive: bool,
        folded: Option<&FoldedText>,
    ) -> Vec<[f32; 4]> {
        self.search_positions(q, case_insensitive, folded)
            .into_iter()
            .map(|(b, _)| b)
            .collect()
    }

    fn search_positions(
        &self,
        q: &str,
        case_insensitive: bool,
        folded: Option<&FoldedText>,
    ) -> Vec<([f32; 4], usize)> {
        let q = q.trim();
        if q.is_empty() || self.chars.is_empty() {
            return Vec::new();
        }
        if !case_insensitive {
            return scan_positions(self.chars.as_str(), q, &self.boxes);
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
        scan_positions(hay, &needle, &self.boxes)
    }

    /// 搜索并返回每处命中带上下文的摘要（跨页结果面板用）。
    pub fn search_with_context(
        &self,
        q: &str,
        case_insensitive: bool,
        folded: Option<&FoldedText>,
    ) -> Vec<([f32; 4], String)> {
        let n = q.trim().chars().count();
        self.search_positions(q, case_insensitive, folded)
            .into_iter()
            .map(|(b, ci)| (b, context_snippet(&self.chars, ci, n, 14)))
            .collect()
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
        // 两个字符都无盒子：不产生命中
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
        assert_eq!(h[0], box_(0.0, 20.0, 1.0, 0.0));
    }

    #[test]
    fn non_overlapping_hits_do_not_overlap_each_other() {
        let p = page_spread("aaaa");
        let h = p.search("aa", false);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0], box_(0.0, 1.0, 2.0, 0.0));
        assert_eq!(h[1], box_(2.0, 1.0, 4.0, 0.0));
    }

    #[test]
    fn multibyte_chars_keep_box_index_alignment() {
        // 中文字符占 3 字节：命中位置按字符下标算，不能按字节
        let p = page_spread("图纸编号A-01说明");
        let h = p.search("A-01", false);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0], box_(4.0, 1.0, 8.0, 0.0));
    }

    #[test]
    fn folded_search_matches_unfolded_result() {
        // 缓存路径（fold + search_in）必须与现折路径一致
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
        assert_eq!(fold_chars("İA"), "ia");
    }
}
