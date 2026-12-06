//! 演示图种子：README 里的标注示意图就是它铺出来的。
//!
//! 只在 `KURISU_DEMO=legend|plan|symbols` 时执行一次，正常运行时一行也不碰
//! （`seed` 由 `main.rs` 里的一处 `if let Ok(which) = std::env::var("KURISU_DEMO")` 调用）。
//!
//! 为什么放在代码里而不是"手工点出来"：这些图要能随时重出。改了标注模型、
//! 换了配色，跑一遍脚本就能看出示意图还对不对；手点的图过一阵就跟代码脱节了。
//!
//! - `legend`：在一张空白 A4 上把标注模块的每种形状摆一遍，旁边写上名字
//! - `plan`：在一张平面图上做真实场景批注（云线、箭头、引线、测量、尺寸）
//! - `symbols`：平面图上放下建筑图库里的门窗符号

use crate::{PdfApp, ANNOT_DEMO_SEEDED};
use kurisupdf::annotations::{LineStyle, Pt, Shape, Style, TextMarkKind};

const INK: [u8; 3] = [45, 55, 70];
const REVIEW: [u8; 3] = [196, 58, 58];
const MEASURE: [u8; 3] = [22, 122, 92];
const FILL_WARM: [u8; 3] = [214, 132, 96];
const HILITE: [u8; 3] = [255, 214, 82];

/// 往当前页铺一批标注。`which` 见模块文档。
pub(crate) fn seed(app: &mut PdfApp, which: &str) {
    if ANNOT_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let page = app.page_index;
    let (pw, ph) = app
        .page_dims
        .get(page)
        .copied()
        .unwrap_or((595.0, 842.0));

    // 演示图纸按 1:100 画在 A1 上：1pt ≈ 0.3528mm（纸面）× 100 = 35.28mm
    app.annot.scale.mm_per_pt = 35.28;
    app.annot.scale.desc = "1:100（演示图纸）".into();
    app.annot.measure_unit = kurisupdf::annotations::MeasureUnit::Meter;

    match which {
        "legend" => legend(app, page, pw, ph),
        "symbols" => symbols(app, page, pw, ph),
        _ => plan(app, page, pw, ph),
    }
}

// ------------------------------------------------------------------ 图例

/// 两列排的图例：左边画形状，右边写名字。
fn legend(app: &mut PdfApp, page: usize, pw: f32, ph: f32) {
    // 按 A4 排版，再等比缩放到实际页面：换任何纸张都不会跑出页面
    let s = (pw / 595.0).min(ph / 842.0);
    // 以"从页面顶部往下"的坐标写字更直观，这里换算成 PDF 的 y 向上
    let p = |x: f32, y: f32| Pt::new(x * s, ph - y * s);

    let mut ink = Style::default();
    ink.stroke = INK;
    ink.width = 1.6;

    let mut measure = ink.clone();
    measure.stroke = MEASURE;

    // 标题
    let mut title = Style::default();
    title.font_size = 25.0;
    title.stroke = INK;
    app.annot.add(
        page,
        Shape::Text {
            pos: p(56.0, 56.0),
            text: "标注模块".into(),
        },
        title,
    );
    let mut sub = Style::default();
    sub.font_size = 10.0;
    sub.stroke = [128, 136, 150];
    app.annot.add(
        page,
        Shape::Text {
            pos: p(58.0, 96.0),
            text: "kurisupdf · 形状 · 节点 · 线型 · 测量".into(),
        },
        sub,
    );
    let mut rule = Style::default();
    rule.stroke = [206, 198, 186];
    rule.width = 1.0;
    app.annot.add(
        page,
        Shape::Line {
            a: p(56.0, 114.0),
            b: p(538.0, 114.0),
            bulge: 0.0,
        },
        rule,
    );

    let rows: [&str; 14] = [
        "矩形",
        "椭圆",
        "直线",
        "箭头",
        "折线（逐边弧）",
        "多边形（填充）",
        "云线（线型）",
        "自由手绘",
        "文字",
        "引线标签",
        "测长",
        "测面积",
        "尺寸标注",
        "高亮 / 删除线",
    ];

    for (i, name) in rows.iter().enumerate() {
        let col = i / 7;
        let row = i % 7;
        let x0 = 56.0 + col as f32 * 262.0;
        let x1 = x0 + 138.0;
        let top = 134.0 + row as f32 * 74.0;
        let mid = top + 13.0;
        let bot = top + 26.0;
        match i {
            0 => app.annot.add(
                page,
                Shape::Rect {
                    a: p(x0, top + 3.0),
                    b: p(x1, bot - 3.0),
                },
                ink.clone(),
            ),
            1 => app.annot.add(
                page,
                Shape::Ellipse {
                    a: p(x0, top + 3.0),
                    b: p(x1, bot - 3.0),
                },
                ink.clone(),
            ),
            2 => app.annot.add(
                page,
                Shape::Line {
                    a: p(x0, mid),
                    b: p(x1, mid),
                    bulge: 0.0,
                },
                ink.clone(),
            ),
            3 => app.annot.add(
                page,
                Shape::Arrow {
                    a: p(x0, bot - 4.0),
                    b: p(x1, top + 4.0),
                    bulge: 0.0,
                },
                ink.clone(),
            ),
            4 => {
                let mut sh = Shape::polyline(vec![
                    p(x0, bot - 3.0),
                    p(x0 + 46.0, top + 3.0),
                    p(x0 + 92.0, bot - 3.0),
                    p(x1, top + 3.0),
                ]);
                if let Shape::Polyline { bulges, .. } = &mut sh {
                    *bulges = vec![0.45, -0.45, 0.45, 0.0];
                }
                app.annot.add(page, sh, ink.clone())
            }
            5 => {
                let mut st = ink.clone();
                st.fill = Some(FILL_WARM);
                st.fill_alpha = 90;
                app.annot.add(
                    page,
                    Shape::polygon(vec![
                        p(x0, top + 3.0),
                        p(x1 - 52.0, top + 3.0),
                        p(x1 - 52.0, mid),
                        p(x1, mid),
                        p(x1, bot - 3.0),
                        p(x0, bot - 3.0),
                    ]),
                    st,
                )
            }
            6 => {
                let mut st = ink.clone();
                st.line_style = LineStyle::Cloud;
                st.stroke = REVIEW;
                app.annot.add(
                    page,
                    Shape::Rect {
                        a: p(x0, top + 3.0),
                        b: p(x1, bot - 3.0),
                    },
                    st,
                )
            }
            7 => {
                let pts: Vec<Pt> = (0..=24)
                    .map(|k| {
                        let t = k as f32 / 24.0;
                        p(x0 + t * (x1 - x0), mid - (t * 6.0).sin() * 9.0)
                    })
                    .collect();
                app.annot.add(page, Shape::Freehand { points: pts }, ink.clone())
            }
            8 => {
                let mut st = Style::default();
                st.font_size = 15.0;
                st.stroke = INK;
                app.annot.add(
                    page,
                    Shape::Text {
                        pos: p(x0, mid),
                        text: "文字标注".into(),
                    },
                    st,
                )
            }
            9 => {
                let mut st = Style::default();
                st.font_size = 12.0;
                st.stroke = INK;
                app.annot.add(
                    page,
                    Shape::Label {
                        pos: p(x0, top + 6.0),
                        anchor: p(x1 - 34.0, bot + 2.0),
                        text: "引线标签".into(),
                    },
                    st,
                )
            }
            10 => app.annot.add(
                page,
                Shape::MeasureLen {
                    points: vec![p(x0, mid + 4.0), p(x1, mid - 4.0)],
                },
                measure.clone(),
            ),
            11 => {
                let mut st = measure.clone();
                st.fill = Some(MEASURE);
                st.fill_alpha = 40;
                app.annot.add(
                    page,
                    Shape::MeasureArea {
                        points: vec![
                            p(x0, top + 3.0),
                            p(x1, top + 3.0),
                            p(x0 + 92.0, bot - 3.0),
                            p(x0, bot - 3.0),
                        ],
                        bulges: vec![0.0; 4],
                    },
                    st,
                )
            }
            12 => app.annot.add(
                page,
                Shape::Dimension {
                    a: p(x0, mid + 8.0),
                    b: p(x1, mid + 8.0),
                    gap: 16.0,
                },
                ink.clone(),
            ),
            _ => {
                // 先写字，再压高亮和删除线（标注按添加顺序叠放）
                let mut txt = Style::default();
                txt.font_size = 13.0;
                txt.stroke = INK;
                app.annot.add(
                    page,
                    Shape::Text {
                        pos: p(x0, mid),
                        text: "图纸里的原文".into(),
                    },
                    txt,
                );
                let mut hi = Style::default();
                hi.fill = Some(HILITE);
                hi.fill_alpha = 110;
                hi.blend = kurisupdf::annotations::BlendMode::Multiply;
                app.annot.add(
                    page,
                    Shape::TextMark {
                        kind: TextMarkKind::Highlight,
                        rects: vec![(p(x0, top + 4.0), p(x0 + 52.0, bot - 6.0))],
                    },
                    hi,
                );
                let mut so = Style::default();
                so.stroke = REVIEW;
                app.annot.add(
                    page,
                    Shape::TextMark {
                        kind: TextMarkKind::Strikeout,
                        rects: vec![(p(x0 + 52.0, top + 4.0), p(x0 + 109.0, bot - 6.0))],
                    },
                    so,
                )
            }
        };
        // 右侧名字
        let mut label = Style::default();
        label.font_size = 12.5;
        label.stroke = [70, 78, 92];
        app.annot.add(
            page,
            Shape::Text {
                pos: p(x1 + 12.0, mid - 2.0),
                text: (*name).into(),
            },
            label,
        );
    }
}

// ------------------------------------------------------------------ 实景

/// 平面图上的一次真实批注：审图意见 + 实测 + 尺寸。
fn plan(app: &mut PdfApp, page: usize, _pw: f32, ph: f32) {
    let _ = ph;
    let p = Pt::new;

    let mut review = Style::default();
    review.stroke = REVIEW;
    review.width = 2.0;

    // 云线：圈住楼梯间
    let mut cloud = review.clone();
    cloud.line_style = LineStyle::Cloud;
    cloud.width = 1.8;
    app.annot.add(
        page,
        Shape::Rect {
            a: p(1468.0, 728.0),
            b: p(1848.0, 1108.0),
        },
        cloud,
    );

    // 引线标签：入口无障碍坡道
    let mut label = Style::default();
    label.stroke = REVIEW;
    label.font_size = 15.0;
    app.annot.add(
        page,
        Shape::Label {
            pos: p(700.0, 1130.0),
            anchor: p(980.0, 900.0),
            text: "入口补无障碍坡道".into(),
        },
        label,
    );

    // 箭头指向柱位
    let mut arrow = review.clone();
    arrow.width = 1.8;
    app.annot.add(
        page,
        Shape::Arrow {
            a: p(1160.0, 1180.0),
            b: p(1235.0, 920.0),
            bulge: 0.0,
        },
        arrow,
    );

    // 文字批注
    let mut note = Style::default();
    note.stroke = [60, 68, 82];
    note.font_size = 17.0;
    app.annot.add(
        page,
        Shape::Text {
            pos: p(1560.0, 1330.0),
            text: "此处标高待确认".into(),
        },
        note,
    );

    // 删除线：面积那一行写错了
    let mut strike = Style::default();
    strike.stroke = REVIEW;
    strike.width = 1.6;
    app.annot.add(
        page,
        Shape::TextMark {
            kind: TextMarkKind::Strikeout,
            rects: vec![(p(699.0, 463.0), p(757.0, 476.0))],
        },
        strike,
    );

    // 实测：沿外墙量一段
    let mut m = Style::default();
    m.stroke = MEASURE;
    m.width = 1.8;
    m.show_measure = true;
    app.annot.add(
        page,
        Shape::MeasureLen {
            points: vec![p(300.0, 1420.0), p(1460.0, 1420.0)],
        },
        m.clone(),
    );

    // 实测面积：OFFICE A
    let mut area = m.clone();
    area.fill = Some(MEASURE);
    area.fill_alpha = 32;
    app.annot.add(
        page,
        Shape::MeasureArea {
            points: vec![
                p(286.0, 404.0),
                p(1042.0, 404.0),
                p(1042.0, 690.0),
                p(286.0, 690.0),
            ],
            bulges: vec![0.0; 4],
        },
        area,
    );

    // 全部不选中：图上只有批注本身
    app.annot.selected = None;
    app.annot.sub = kurisupdf::annotations::SubSel::None;
}

// ------------------------------------------------------------------ 图库

/// 门窗符号摆在图上，配合图库面板一起截图。
fn symbols(app: &mut PdfApp, page: usize, _pw: f32, _ph: f32) {
    let p = Pt::new;
    let mut st = Style::default();
    st.stroke = [40, 48, 60];
    st.width = 1.6;

    // 放在没有既开门窗的墙段上，一眼能看出"这两个是刚放上去的"
    for (id, x, y, w, h) in [
        ("door-single", 560.0, 382.0, 84.0, 86.0),
        ("door-single", 740.0, 382.0, 84.0, 86.0),
        ("window-double", 1080.0, 1388.0, 200.0, 30.0),
        ("window-double", 1360.0, 1388.0, 160.0, 30.0),
    ] {
        if app.symbols.get(id).is_some() {
            app.annot.add(
                page,
                Shape::Symbol {
                    id: id.to_string(),
                    a: p(x, y),
                    b: p(x + w, y + h),
                },
                st.clone(),
            );
        }
    }
    app.annot.selected = None;
    app.annot.sub = kurisupdf::annotations::SubSel::None;
}
