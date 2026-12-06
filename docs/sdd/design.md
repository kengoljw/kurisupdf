# design.md

> 版本 `v0-retrofit` —— 从现有代码逆向。每一节映射到 `requirements.md` 的 REQ/NFR。
> 数据模型字段来自真实结构体；未确认处标 `[unknown]` 或 `[TO VERIFY]`。

## 1. 架构分层

```
UI 胶水（bin）        main.rs · sidebar · search · textsel · winbar · titlebar
                      snap · theme · icons · fonts
领域模型（lib）        geometry · annotations · symbols · layout
渲染（lib）            render（线程+请求通道）· pdfffi（裸 FFI）· softrender（CPU）
PDF I/O（lib）         pdfedit（读/解析）· pdfwrite（写回）· pdfcrypt（加密）
平台/进程（lib）        mem · pdfguard · clipboard · console
```

依赖单向：UI → 领域/渲染/IO → 平台；领域模型禁止反向依赖 UI 或 PDFium。
（`src/lib.rs` 16 个 `pub mod`：annotations/geometry/icons/icons_data/layout/mem/pdfcrypt/
pdfguard/pdfffi/pdfedit/pdfwrite/render/snap/softrender/symbols/theme。）

## 2. 数据模型

### Annotation（标注，`src/annotations.rs`）→ REQ-005..009
```
Annotation { id: u64, page: usize, shape: Shape, style: Style,
             content: String, from_pdf: bool, visible: bool,
             locked: bool, rot: f32, label_off: Pt }
Shape = Line | Polyline | Rect | Ellipse | Polygon | Text | TextMark
      | Dimension | Area | Cloud | Rotated | [Symbol{id,a,b} —— 待加]
```
- `id` 全局唯一；`Shape::rotated` 烘焙旋转不改原形。
- 持久化：`AnnotStore`；PDF 自带标注懒加载（`scan_pdf_annots`）。

### 渲染缓存（`src/main.rs` DocState）→ REQ-002 / NFR-002
```
PageTex { width_px, tex, color: Option<Arc<ColorImage>> }   // color 仅当前页（吸附/吸管）
RegionTex { region: Region, width_px, tex }                 // 深度缩放区域图
page_textures: HashMap<usize, PageTex>
region_tex: HashMap<usize, RegionTex>
requested / region_requested: HashMap<usize, …>            // 在途标记
```
- LRU 按"距当前页距离"淘汰，绝不动可见页（`evict_page_textures`）。

### 区域渲染 FFI（`src/pdfffi.rs`）→ REQ-002 / NFR-003
```
Region { x, y, w, h }          // PDF 点，左上原点、y 向下
PdfFfi { fns: Fns, doc }        // LoadLibraryW + GetProcAddress 拿稳定导出
FPDF_RenderPageBitmapWithMatrix // a=sx, d=sy, e=-x*sx, f=-y*sy（实测 y-down）
```
- 整页拆横条（0.6MP/条）渲染，每条约一次 `LoadPage`。

### 符号库（`src/symbols.rs`）→ REQ-009
```
SymbolPath（0..1 归一化、y-up）· SymbolText · SymbolDef{place/place_texts/normalized_bounds}
SymbolLibrary { builtin / load_dir / add / get / all / categories / search }
```

## 3. 文件结构（顶层两层）

```
src/
  main.rs（~10.6k 行，UI 状态+事件循环+特性接线）  ← 最大维护风险
  annotations.rs geometry.rs symbols.rs layout.rs    # 领域
  render.rs pdfffi.rs softrender.rs                  # 渲染
  pdfedit.rs pdfwrite.rs pdfcrypt.rs                 # IO
  mem.rs pdfguard.rs clipboard.rs console.rs         # 平台
  sidebar.rs search.rs textsel.rs snap.rs theme.rs
  icons.rs icons_data.rs winbar.rs titlebar.rs fonts.rs
lib/bin/pdfium.dll   fonts/   assets/   docs/   scripts/   dist/
```

## 4. 组件 → REQ 映射

| 组件 | 满足 |
|---|---|
| render（Renderer/RegionRenderer）| REQ-002、NFR-003、NFR-004 |
| pdfguard | NFR-004（PDFium 非线程安全 → 全局锁）|
| mem | NFR-002、NFR-005 |
| snap（PageSampler + 亚像素）| REQ-007 |
| pdfwrite | REQ-010、REQ-011 |
| pdfcrypt | REQ-012 |
| winbar/titlebar/icons | REQ-015 |
| console（attach_parent + panic 日志）| REQ-014 |

## 5. 关键常量

`MAX_RENDER_W=8000` · `max_render_pixels()` 16MP/10MP · `cache_pixel_budget()` 40MP/16MP ·
`MAX_REGION_PIXELS=12_000_000` · `FAST_PREVIEW_W=900` · `REUSE_RATIO=0.92` ·
`PAGE_GAP=12.0` · `PROPS_W=238.0`

## 6. 未决问题（Open Questions）

1. `main.rs` 拆分：拆成 `app/state|view|input|features` 的分阶段方案何时执行？（见 tasks.md Phase 3）
2. `Tool` 枚举是否从 `main.rs` 下沉到 `annotations`？
3. 加密 `pdfcrypt` 是否补已知答案测试向量（防回归）？
4. 区域纹理键 `region-{page}` 只含页码：将来多视口/画中画需要 `page+region`。
5. `render` 的 `busy` 计数器语义（在途计数 vs 在途代次）——review #1 待修。
