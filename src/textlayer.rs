//! 文本层：把每页的"字符 + 包围盒"抽出来存一份。
//!
//! 为什么要自己存：pdfium 的 `page.text()` 每次都会重新解析整页文本（`FPDFText_LoadPage`），
//! 密集图纸一页就是几百毫秒。抽一次、存下来，之后搜索就是**纯字符串匹配**，不碰 pdfium、
//! 不需要全局锁、不占渲染线程——50 页全文搜索"首次数秒、后续 <100ms"就是这么来的。
//!
//! 本模块只做纯数据 + 纯函数（不依赖 pdfium），所以能 `cargo test --lib` 直接测。
//! 抽取（`PdfPageText` → `PageText`）在 `search.rs` 里做，那里才碰 pdfium。

/// 一页的文本层。`chars` 和 `boxes` 下标对齐。
#[derive(Clone, Debug, Default)]
pub struct PageText {
    /// 按定义顺序排好的字符（无法映射到 Unicode 的记 U+FFFD）
    pub chars: String,
    /// 每个字符的包围盒，`[left, top, right, bottom]`（pdfium 的 PDF 点，y 向上）。
    /// 没有盒子的字符（装饰/无字形）记全 `NaN`，搜索时会跳过。
    pub boxes: Vec<[f32; 4]>,
}

impl PageText {
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// 在页内找 `q` 的所有出现，返回每处的**合并包围盒**（`[left, top, right, bottom]`）。
    ///
    /// 命中跨越多行时合并盒会跨行——高亮时整块涂上去，行为可预期。
    /// 纯字符串操作，不调 pdfium。
    pub fn search(&self, q: &str, case_insensitive: bool) -> Vec<[f32; 4]> {
        let q = q.trim();
        if q.is_empty() || self.chars.is_empty() {
            return Vec::new();
        }
        let hay: Vec<char> = self.chars.chars().collect();
        let h = hay.len();
        let mut needle: Vec<char> = q.chars().collect();
        if needle.is_empty() || needle.len() > h {
            return Vec::new();
        }
        // 大小写：逐字符小写（取 to_lowercase 的第一个字符，ASCII 是一一映射）
        let lc = |c: &mut char| *c = c.to_lowercase().next().unwrap_or(*c);
        if case_insensitive {
            for c in needle.iter_mut() {
                lc(c);
            }
        }
        let hay_lc: Vec<char> = if case_insensitive {
            hay.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect()
        } else {
            hay
        };
        let n = needle.len();

        let mut out = Vec::new();
        let mut i = 0usize;
        while i + n <= h {
            let mut j = 0usize;
            while j < n && hay_lc[i + j] == needle[j] {
                j += 1;
            }
            if j == n {
                // 合并 [i, i+n) 的盒子（跳过无盒子的字符）。
                // 注意 y 向上：top 是较大的 y（取 max），bottom 是较小的 y（取 min）。
                let mut l = f32::INFINITY;
                let mut t = f32::NEG_INFINITY;
                let mut r = f32::NEG_INFINITY;
                let mut b = f32::INFINITY;
                for k in i..i + n {
                    if let Some(bx) = self.boxes.get(k) {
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
                i += n; // 非重叠（标准搜索器的行为）
            } else {
                i += 1;
            }
        }
        out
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
            &(0..9).map(|i| box_(i as f32 * 3.0, 1.0, i as f32 * 3.0 + 3.0, -1.0)).collect::<Vec<_>>(),
        );
        let hits = p.search("aa", false);
        assert_eq!(hits.len(), 2, "两个 'aa' 都要找出来（非重叠）");
    }

    #[test]
    fn case_insensitive_matches_but_exact_does_not() {
        let p = page(
            "HeLLo world",
            &(0..11).map(|i| box_(i as f32, 1.0, i as f32 + 1.0, 0.0)).collect::<Vec<_>>(),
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
}
