use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub page: usize,
    pub shape: Shape,
    pub style: Style,
    pub content: String,
    pub from_pdf: bool,
    /// 列表中隐藏（不绘制、不命中）
    #[serde(default = "bool_true")]
    pub visible: bool,
    /// 锁定：不可选/拖/删
    #[serde(default)]
    pub locked: bool,
    /// 旋转角（弧度，绕自身包围盒中心，正=顺时针）。
    #[serde(default)]
    pub rot: f32,
    /// 测量文字相对默认位置的偏移（用户拖动文字）。
    #[serde(default)]
    pub label_off: Pt,
    /// 图库符号的文字属性覆盖（与 SymbolDef.texts 按下标对应）。
    #[serde(default)]
    pub symbol_texts: Vec<String>,
    /// 图库符号尺寸锁定（锁定后属性改尺寸/拖手柄都不改大小）。
    #[serde(default)]
    pub symbol_size_locked: bool,
}

impl Annotation {
    /// 旋转中心：未旋转包围盒中心，保证旋转稳定。
    pub fn center(&self) -> Pt {
        // 文字形状的 bounds 只有一个点；用估算文字框中心，旋转和选中手柄才围着文字转。
        let (a, b) = if matches!(self.shape, Shape::Text { .. }) {
            self.shape
                .text_box(self.style.font_size)
                .unwrap_or_else(|| self.shape.bounds())
        } else {
            self.shape.bounds()
        };
        Pt::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
    }

    pub fn rot_pt(&self, p: Pt) -> Pt {
        rotate_pt(p, self.center(), self.rot)
    }

    /// 旋转坐标 → 形状坐标（命中检测/拖手柄用）。
    pub fn unrot_pt(&self, p: Pt) -> Pt {
        rotate_pt(p, self.center(), -self.rot)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Draft {
    pub page: usize,
    pub shape: Shape,
    pub style: Style,
}

/// 选中标注内部的子元素（顶点或边）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubSel {
    None,
    Vertex(usize),
    Edge(usize),
}

/// 图层调整方向（数组末尾为最上层，先被点中）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerMove {
    Forward,
    Backward,
    Front,
    Back,
}

impl LayerMove {
    pub fn label(self) -> &'static str {
        match self {
            LayerMove::Forward => "上移一层",
            LayerMove::Backward => "下移一层",
            LayerMove::Front => "置于顶层",
            LayerMove::Back => "置于底层",
        }
    }
}

/// 标注集合与当前工具/样式状态。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnnotStore {
    pub items: Vec<Annotation>,
    /// 已按图幅尺寸做过一次规范化（GB/T 50001 推荐字高）。置位后打开不再自动调整，
    /// 保留用户手动调整的大小；随项目文件持久化。
    #[serde(default)]
    pub auto_sized: bool,
    #[serde(default = "default_tool")]
    pub tool: Tool,
    /// 跟随选中标注编辑的样式。
    pub style: Style,
    /// 「存为默认」保存的新建样式。
    #[serde(default)]
    pub default_style: Style,
    #[serde(default)]
    pub seq: SeqConfig,
    #[serde(default)]
    pub selected: Option<u64>,
    /// 多选集合（含 `selected`）。
    #[serde(skip)]
    pub multi: std::collections::BTreeSet<u64>,
    #[serde(default = "default_subsel")]
    pub sub: SubSel,
    #[serde(default)]
    pub draft: Option<Draft>,

    /// 被接管（改过/删过）的 PDF 自带标注 `(页, /Annots 下标)`，记入项目文件，
    /// 避免下次打开重新导入而叠两份。
    #[serde(default)]
    pub hidden_pdf: std::collections::BTreeSet<(usize, usize)>,
    /// 运行时映射：标注 id → `(页, /Annots 下标)`，不写文件。
    #[serde(skip)]
    pdf_slots: std::collections::HashMap<u64, (usize, usize)>,

    /// 图纸比例尺：1 PDF 点 = 多少 mm 实际。
    #[serde(default)]
    pub scale: ScaleCal,
    #[serde(default = "default_measure_unit")]
    pub measure_unit: MeasureUnit,
    #[serde(default)]
    next_id: u64,
    /// 撤销栈（快照），不写入项目文件。
    #[serde(skip)]
    pub(super) undo: Vec<UndoSnap>,
    #[serde(skip)]
    redo: Vec<UndoSnap>,
    /// 样式编辑去抖：最近一次推栈的 (id, 时刻)。
    #[serde(skip)]
    style_undo_key: Option<(u64, std::time::Instant)>,

    /// 修订号：任何用户可见改动自增一次，供 `user_hash()` 缓存命中判断（R4-1）。
    #[serde(skip)]
    rev: u64,
    /// 缓存的用户哈希：(修订号, 哈希值)；不写文件、不进序列化。
    #[serde(skip)]
    user_hash_cache: std::cell::Cell<Option<(u64, u64)>>,
}

/// 撤销快照：状态 + 推栈当时的结构哈希。
/// 哈希随快照一起算好，比结为每次编辑重算两次省一次。
#[derive(Clone, Debug)]
pub(super) struct UndoSnap {
    state: AnnotStore,
    hash: u64,
}

impl AnnotStore {
    /// 快照 + 已算好的结构哈希（一次算，给撤销栈顶比对用）。
    fn snap_with_hash(&self) -> UndoSnap {
        UndoSnap {
            state: self.state_clone(),
            hash: self.structural_hash(),
        }
    }

    /// 只拷文档状态，不拷撤销/重做栈（derive Clone 会深拷整栈，慢且占内存），历史栈置空。
    fn state_clone(&self) -> AnnotStore {
        AnnotStore {
            items: self.items.clone(),
            auto_sized: self.auto_sized,
            tool: self.tool,
            style: self.style.clone(),
            default_style: self.default_style.clone(),
            seq: self.seq,
            selected: self.selected,
            multi: self.multi.clone(),
            sub: self.sub,
            draft: self.draft.clone(),
            hidden_pdf: self.hidden_pdf.clone(),
            pdf_slots: self.pdf_slots.clone(),
            scale: self.scale.clone(),
            measure_unit: self.measure_unit,
            next_id: self.next_id,
            undo: Vec::new(),
            redo: Vec::new(),
            style_undo_key: self.style_undo_key,
            rev: self.rev,
            user_hash_cache: self.user_hash_cache.clone(),
        }
    }

    /// 标记用户可见状态已改动：推进修订号并丢弃哈希缓存。
    /// 直接改 `items` / `scale` / `measure_unit` / `seq` 等字段后必须调用。
    pub fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
        self.user_hash_cache.set(None);
    }

    /// 改动前压入撤销栈；与栈顶相同的快照忽略。
    pub fn push_undo(&mut self) {
        // 哈希只算一次：快照里已带一份，堆顶比对直接用它
        let snap = self.snap_with_hash();
        if let Some(top) = self.undo.last() {
            if top.hash == snap.hash {
                return;
            }
        }
        self.undo.push(snap);
        if self.undo.len() > 60 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// 样式编辑去抖：同一目标 1.2 秒内的连续修改只记一次。
    pub fn push_undo_style(&mut self, id: u64) {
        let now = std::time::Instant::now();
        if let Some((last_id, last_t)) = self.style_undo_key {
            if last_id == id && now.duration_since(last_t) < std::time::Duration::from_millis(1200) {
                return;
            }
        }
        self.style_undo_key = Some((id, now));
        self.push_undo();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        // 当前状态进 redo；`*self = prev` 会清空两栈，先取出再放回
        let cur = self.snap_with_hash();
        let undo = std::mem::take(&mut self.undo);
        let mut redo = std::mem::take(&mut self.redo);
        *self = prev.state;
        self.undo = undo;
        redo.push(cur);
        self.redo = redo;
        self.touch();
        self.clear_selection();
        self.draft = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let cur = self.snap_with_hash();
        let mut undo = std::mem::take(&mut self.undo);
        let redo = std::mem::take(&mut self.redo);
        *self = next.state;
        undo.push(cur);
        self.undo = undo;
        self.redo = redo;
        self.touch();
        self.clear_selection();
        self.draft = None;
        true
    }
}

fn default_measure_unit() -> MeasureUnit {
    MeasureUnit::Mm
}

fn default_tool() -> Tool {
    Tool::Select
}

fn default_subsel() -> SubSel {
    SubSel::None
}

impl AnnotStore {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            auto_sized: false,
            tool: Tool::Select,
            style: Style::default(),
            default_style: Style::default(),
            seq: SeqConfig::default(),
            selected: None,
            multi: Default::default(),
            sub: SubSel::None,
            draft: None,
            hidden_pdf: Default::default(),
            pdf_slots: Default::default(),
            scale: ScaleCal::default(),
            measure_unit: MeasureUnit::Mm,
            next_id: 1,
            undo: Vec::new(),
            redo: Vec::new(),
            style_undo_key: None,
            rev: 0,
            user_hash_cache: std::cell::Cell::new(None),
        }
    }

    /// 自动编号结果（不存进标注，按当前设置实时计算；编号关闭返回空表）。
    pub fn seq_numbers(&self) -> std::collections::HashMap<u64, u32> {
        seq_numbers_for(&self.items, &self.seq)
    }

    /// 这一条带序号的实际文字。
    pub fn display_text(
        &self,
        a: &Annotation,
        nums: &std::collections::HashMap<u64, u32>,
    ) -> String {
        seq_text(a, &self.seq, nums)
    }

    /// 结构哈希（待保存判定）：只算用户标注，跳过懒加载的 PDF 标注，避免翻页误报。
    /// 走修订号缓存（R4-1）：修订号未变时不再每帧全量重算。
    pub fn user_hash(&self) -> u64 {
        let cached = self.user_hash_cache.get();
        #[cfg(not(debug_assertions))]
        if let Some((rev, h)) = cached {
            if rev == self.rev {
                return h;
            }
        }
        let computed = self.compute_user_hash();
        #[cfg(debug_assertions)]
        if let Some((rev, h)) = cached {
            if rev == self.rev {
                debug_assert_eq!(
                    h, computed,
                    "AnnotStore 被改动但没调用 touch()：修订号未变、用户哈希却变了"
                );
            }
        }
        self.user_hash_cache.set(Some((self.rev, computed)));
        computed
    }

    /// 真正计算用户哈希（FNV），只在修订号变化后调用。
    fn compute_user_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x100000001b3);
        };
        let mut buf: Vec<u8> = Vec::new();
        mix(self.scale.mm_per_pt.to_bits() as u64);
        mix(self.measure_unit as u64);
        buf.clear();
        if serde_json::to_writer(&mut buf, &self.seq).is_ok() {
            for b in &buf {
                mix(*b as u64);
            }
        }
        let mine: Vec<&Annotation> = self.items.iter().filter(|a| !a.from_pdf).collect();
        mix(mine.len() as u64);
        for a in mine {
            mix(a.id);
            mix(a.page as u64);
            mix(a.shape.points_count() as u64);
            mix(a.rot.to_bits() as u64);
            // 样式/内容用序列化数据哈希，新增字段不会漏
            buf.clear();
            if serde_json::to_writer(&mut buf, &(&a.style, &a.shape, &a.content)).is_ok() {
                for b in &buf {
                    mix(*b as u64);
                }
            }
        }
        h
    }

    /// 读某页 PDF 标注；返回 false 表示 PDFium 正忙，调用方下一帧重试。
    pub fn load_page_from_pdf(
        &mut self,
        doc: &PdfDocument<'_>,
        page_idx: usize,
        infos: Option<&PageAnnots>,
        disp_size: (f32, f32),
    ) -> bool {
        // PDFium 非线程安全：主线程只 try，忙时放弃本次
        let Some(_guard) = crate::pdfguard::try_lock() else {
            return false;
        };
        let Ok(page) = doc.pages().get(page_idx as i32) else {
            return true;
        };
        let (rotate, infos) = match infos {
            Some(p) => (p.rotate, Some(p.annots.as_slice())),
            None => (0, None),
        };
        for (i, annot) in page.annotations().iter().enumerate() {
            // 已被接管：以项目文件里的版本为准
            if self.hidden_pdf.contains(&(page_idx, i)) {
                continue;
            }
            let info = infos.and_then(|list| list.get(i));
            if let Some(a) = convert_pdf_annotation(page_idx, &annot, info, rotate, disp_size) {
                let id = self.alloc_id();
                self.items.push(Annotation { id, ..a });
                self.pdf_slots.insert(id, (page_idx, i));
            }
        }
        true
    }

    /// 导出/写回时需要移除的原 PDF 标注槽位：
    /// 已接管/删除的，以及 KurisuPDF 能重新规范写出的 PDF 自带标注（修复旧版乱码/红底等）。
    pub fn export_hidden_pdf(&self) -> std::collections::BTreeSet<(usize, usize)> {
        let mut out = self.hidden_pdf.clone();
        for a in &self.items {
            if !a.visible || !a.from_pdf {
                continue;
            }
            if matches!(
                a.shape,
                Shape::Text { .. }
                    | Shape::Label { .. }
                    | Shape::Rect { .. }
                    | Shape::Ellipse { .. }
                    | Shape::Line { .. }
                    | Shape::Freehand { .. }
                    | Shape::TextMark { .. }
            ) {
                if let Some(slot) = self.pdf_slots.get(&a.id) {
                    out.insert(*slot);
                }
            }
        }
        out
    }

    pub fn structural_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x100000001b3);
        };
        mix(self.items.len() as u64);
        mix(self.scale.mm_per_pt.to_bits() as u64);
        mix(self.measure_unit as u64);
        for a in &self.items {
            mix(a.id);
            mix(a.page as u64);
            mix(a.shape.points_count() as u64);
            for p in a.shape.control_points() {
                mix(p.x.to_bits() as u64);
                mix(p.y.to_bits() as u64);
            }
            mix(a.style.width.to_bits() as u64);
            mix(u32::from_le_bytes([
                a.style.stroke[0],
                a.style.stroke[1],
                a.style.stroke[2],
                a.style.opacity,
            ]) as u64);
            mix(a.style.line_style as u64);
            mix(a.style.font_size.to_bits() as u64);
            // 边框/填充开关也算结构变化，需进撤销并触发保存
            mix(a.style.text_frame as u64);
            mix(a.style.text_font.as_index() as u64);
            mix(a.style.len_meters as u64);
            mix(a.style.dim_offset_mm.to_bits() as u64);
            mix(a.style.fill.map(|f| f[0] as u64).unwrap_or(0) * 31 + a.style.fill_alpha as u64);
            if let Some(t) = a.shape.text() {
                for b in t.bytes() {
                    mix(b as u64);
                }
            }
        }
        h
    }

    /// 序列化成项目文件（JSON），只保存用户标注与比例尺。
    pub fn to_project_json(&self) -> String {
        // 不导出撤销/重做栈；PDF 导入标注每次重新读取，不写入文件
        let mut out = self.state_clone();
        out.items.retain(|a| !a.from_pdf);
        out.selected = None;
        out.sub = SubSel::None;
        out.draft = None;
        serde_json::to_string_pretty(&out).unwrap_or_default()
    }

    /// 从 JSON 文本恢复（测试与文件加载共用）。
    pub fn from_project_json(text: &str) -> std::result::Result<Self, String> {
        let mut store: AnnotStore =
            serde_json::from_str(text).map_err(|e| format!("JSON 解析失败: {e}"))?;
        store.selected = None;
        store.sub = SubSel::None;
        store.draft = None;
        // 新 id 不能和已有标注撞车
        let max_id = store.items.iter().map(|a| a.id).max().unwrap_or(0);
        store.next_id = store.next_id.max(max_id + 1);
        Ok(store)
    }

    /// 从项目文件加载；文件不存在返回 Err，调用方静默忽略；超 32MB 直接拒绝。
    pub fn load_project(path: &std::path::Path) -> std::result::Result<Self, String> {
        const MAX_SIDECAR_BYTES: u64 = 32 * 1024 * 1024;
        let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.len() > MAX_SIDECAR_BYTES {
            return Err(format!(
                "{}: 项目文件过大（{} 字节 > 32MB）",
                path.display(),
                meta.len()
            ));
        }
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut store = Self::from_project_json(&text)?;
        store.selected = None;
        store.sub = SubSel::None;
        store.draft = None;
        Ok(store)
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn add(&mut self, page: usize, shape: Shape, style: Style) -> u64 {
        let id = self.alloc_id();
        self.items.push(Annotation {
            id,
            page,
            shape,
            style,
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
            symbol_texts: Vec::new(),
            symbol_size_locked: false,
        });
        self.touch();
        id
    }

    pub fn delete_selected(&mut self) -> bool {
        let ids = self.selected_ids();
        if ids.is_empty() {
            return false;
        }
        // 删除 PDF 标注要记入 hidden_pdf，否则重新打开会再导入
        for id in &ids {
            if let Some(slot) = self.pdf_slots.get(id).copied() {
                self.hidden_pdf.insert(slot);
            }
        }
        let before = self.items.len();
        self.items.retain(|a| !ids.contains(&a.id));
        let changed = self.items.len() != before;
        if changed {
            self.touch();
            self.clear_selection();
        }
        changed
    }

    pub fn clear_user(&mut self) {
        // 一并释放已接管原件，否则「清空」后它们会永远消失
        self.hidden_pdf.clear();
        self.items.retain(|a| a.from_pdf);
        self.selected = None;
        self.sub = SubSel::None;
        self.draft = None;
        self.touch();
    }

    /// 当前所有选中的 id。
    pub fn selected_ids(&self) -> Vec<u64> {
        if !self.multi.is_empty() {
            return self.multi.iter().copied().collect();
        }
        self.selected.into_iter().collect()
    }

    pub fn select_only(&mut self, id: u64) {
        self.multi.clear();
        self.multi.insert(id);
        self.selected = Some(id);
    }

    /// Shift+点击：切换多选成员。
    pub fn toggle_multi(&mut self, id: u64) {
        if !self.multi.remove(&id) {
            self.multi.insert(id);
        }
        self.selected = self.multi.iter().next_back().copied();
    }

    pub fn set_multi<I: IntoIterator<Item = u64>>(&mut self, ids: I) {
        self.multi = ids.into_iter().collect();
        self.selected = self.multi.iter().next_back().copied();
    }

    pub fn clear_selection(&mut self) {
        self.multi.clear();
        self.selected = None;
        self.sub = SubSel::None;
    }

    /// 矩形框选：与包围盒相交的标注。
    pub fn ids_in_rect(&self, page: usize, min: Pt, max: Pt) -> Vec<u64> {
        let (x0, x1) = (min.x.min(max.x), min.x.max(max.x));
        let (y0, y1) = (min.y.min(max.y), min.y.max(max.y));
        self.items
            .iter()
            .filter(|a| a.page == page && a.visible && !a.locked)
            .filter(|a| {
                let (bmin, bmax) = a.shape.bounds();
                bmax.x >= x0 && bmin.x <= x1 && bmax.y >= y0 && bmin.y <= y1
            })
            .map(|a| a.id)
            .collect()
    }

    /// 能否向该方向移动；避免无效压栈。
    pub fn can_reorder(&self, ids: &[u64], dir: LayerMove) -> bool {
        let sel: std::collections::HashSet<u64> = ids.iter().copied().collect();
        if sel.is_empty() || self.items.is_empty() {
            return false;
        }
        let picked: Vec<bool> = self.items.iter().map(|a| sel.contains(&a.id)).collect();
        let n = picked.len();
        match dir {
            LayerMove::Forward => {
                (0..n.saturating_sub(1)).any(|i| picked[i] && !picked[i + 1])
            }
            LayerMove::Backward => (1..n).any(|i| picked[i] && !picked[i - 1]),
            LayerMove::Front => (0..n).any(|i| picked[i] && picked[i + 1..].iter().any(|p| !*p)),
            LayerMove::Back => (0..n).any(|i| !picked[i] && picked[i + 1..].iter().any(|p| *p)),
        }
    }

    /// 调整图层顺序（数组末尾=最上层）；多选保持相对顺序，返回是否变化。
    pub fn reorder(&mut self, ids: &[u64], dir: LayerMove) -> bool {
        let sel: std::collections::HashSet<u64> = ids.iter().copied().collect();
        if sel.is_empty() || self.items.is_empty() {
            return false;
        }
        let before: Vec<u64> = self.items.iter().map(|a| a.id).collect();
        match dir {
            LayerMove::Front => {
                let (keep, moved): (Vec<Annotation>, Vec<Annotation>) = self
                    .items
                    .drain(..)
                    .partition(|a| !sel.contains(&a.id));
                let mut out = keep;
                out.extend(moved);
                self.items = out;
            }
            LayerMove::Back => {
                let (keep, moved): (Vec<Annotation>, Vec<Annotation>) = self
                    .items
                    .drain(..)
                    .partition(|a| !sel.contains(&a.id));
                let mut out = moved;
                out.extend(keep);
                self.items = out;
            }
            LayerMove::Forward => {
                // 从后往前整体移块，避免叠内自相干扰
                for i in (0..self.items.len().saturating_sub(1)).rev() {
                    if sel.contains(&self.items[i].id) && !sel.contains(&self.items[i + 1].id) {
                        self.items.swap(i, i + 1);
                    }
                }
            }
            LayerMove::Backward => {
                for i in 1..self.items.len() {
                    if sel.contains(&self.items[i].id) && !sel.contains(&self.items[i - 1].id) {
                        self.items.swap(i, i - 1);
                    }
                }
            }
        }
        let changed = self.items.iter().map(|a| a.id).collect::<Vec<u64>>() != before;
        if changed {
            self.touch();
        }
        changed
    }

    pub fn get(&self, id: u64) -> Option<&Annotation> {
        self.items.iter().find(|a| a.id == id)
    }

    /// 可变访问即接管：PDF 标注转成用户标注并记入 hidden_pdf，撤销可一起复原。
    /// 一律 `touch()`：保守多记一次修订，避免漏掉调用方的修改（多记只多算一次哈希，不会误报未保存）。
    pub fn get_mut(&mut self, id: u64) -> Option<&mut Annotation> {
        let idx = self.items.iter().position(|a| a.id == id)?;
        let slot = self.pdf_slots.get(&id).copied();
        if self.items[idx].from_pdf {
            self.items[idx].from_pdf = false;
            if let Some(slot) = slot {
                self.hidden_pdf.insert(slot);
            }
        }
        self.touch();
        Some(&mut self.items[idx])
    }

    pub fn apply_style_to_selected(&mut self) {
        let style = self.style.clone();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let changed = ids.iter().any(|id| {
            self.get(*id)
                .map(|a| !a.locked && a.style != style)
                .unwrap_or(false)
        });
        if !changed {
            return;
        }
        if let Some(first) = ids.first() {
            self.push_undo_style(*first);
        }
        for id in ids {
            if let Some(a) = self.get_mut(id) {
                a.style = style.clone();
            }
        }
    }

    pub fn selected_mut(&mut self) -> Option<&mut Annotation> {
        let id = self.selected?;
        self.get_mut(id)
    }

    pub fn hit_test(&self, page: usize, pt: Pt, tolerance: f32) -> Option<u64> {
        for a in self.items.iter().rev() {
            if a.page != page || !a.visible || a.locked {
                continue;
            }
            if shape_hit(&a.shape, a.style.font_size, a.unrot_pt(pt), tolerance) {
                return Some(a.id);
            }
        }
        None
    }

    /// 命中同位置所有标注（最上层在前），供候选/Alt+点击轮换；`hit_test` 只给最上层会漏小框。
    pub fn hit_test_all(&self, page: usize, pt: Pt, tolerance: f32) -> Vec<u64> {
        self.items
            .iter()
            .rev()
            .filter(|a| a.page == page && a.visible && !a.locked)
            .filter(|a| shape_hit(&a.shape, a.style.font_size, a.unrot_pt(pt), tolerance))
            .map(|a| a.id)
            .collect()
    }

    /// 旋转手柄位置：包围盒上边中点上方 offset（PDF 单位，由调用方定）。
    pub fn rotation_handle(&self, page: usize, up: f32) -> Option<(u64, Pt)> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page || a.locked {
            return None;
        }
        let (min, max) = a.shape.bounds();
        let mid = Pt::new((min.x + max.x) * 0.5, min.y);
        Some((id, a.rot_pt(Pt::new(mid.x, mid.y - up))))
    }

    pub fn hit_control_point(&self, page: usize, pt: Pt, tolerance: f32) -> Option<(u64, usize)> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page {
            return None;
        }
        let q = a.unrot_pt(pt);
        for (idx, cp) in a.shape.control_points().iter().enumerate() {
            if cp.dist(&q) <= tolerance {
                return Some((id, idx));
            }
        }
        None
    }

    pub fn hit_arc_handle(&self, page: usize, pt: Pt, tolerance: f32) -> Option<u64> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page {
            return None;
        }
        let q = a.unrot_pt(pt);
        if let Some(h) = a.shape.arc_handle() {
            if h.dist(&q) <= tolerance {
                return Some(id);
            }
        }
        None
    }

    /// 命中边中点手柄，返回 (id, edge_idx, 是否弧线)；直线边单击插点，弧线边拖动调曲率。
    pub fn hit_edge_midpoint(
        &self,
        page: usize,
        pt: Pt,
        tolerance: f32,
    ) -> Option<(u64, usize, bool)> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page {
            return None;
        }
        let q = a.unrot_pt(pt);
        for i in 0..a.shape.edge_count() {
            if let Some(m) = a.shape.edge_midpoint(i) {
                if m.dist(&q) <= tolerance {
                    return Some((id, i, a.shape.edge_is_curved(i)));
                }
            }
        }
        None
    }

    /// 命中边线（选中边），返回最近 (id, edge_idx)。
    pub fn hit_edge_line(&self, page: usize, pt: Pt, tolerance: f32) -> Option<(u64, usize)> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page {
            return None;
        }
        let mut best: Option<(usize, f32)> = None;
        for i in 0..a.shape.edge_count() {
            if let Some(d) = a.shape.dist_to_edge(i, pt) {
                if d <= tolerance && best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some((i, d));
                }
            }
        }
        best.map(|(i, _)| (id, i))
    }

}

impl Default for AnnotStore {
    fn default() -> Self {
        Self::new()
    }
}
