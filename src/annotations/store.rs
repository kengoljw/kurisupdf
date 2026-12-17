use super::*;

/// 一个标注。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub page: usize,
    pub shape: Shape,
    pub style: Style,
    pub content: String,
    pub from_pdf: bool,
    /// 列表里可隐藏（不绘制、不命中）
    #[serde(default = "bool_true")]
    pub visible: bool,
    /// 锁定：不可选中/拖动/删除
    #[serde(default)]
    pub locked: bool,
    /// 旋转角（弧度，绕自身包围盒中心，正=顺时针）。0 表示没转过。
    #[serde(default)]
    pub rot: f32,
    /// 测量文字（长度/面积）相对默认位置的偏移，用户拖动文字改变它。
    #[serde(default)]
    pub label_off: Pt,
}

impl Annotation {
    /// 旋转中心：自身包围盒中心（用未旋转的包围盒，转起来才稳定）。
    pub fn center(&self) -> Pt {
        let (a, b) = self.shape.bounds();
        Pt::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
    }

    /// 形状坐标 → 旋转后的坐标。
    pub fn rot_pt(&self, p: Pt) -> Pt {
        rotate_pt(p, self.center(), self.rot)
    }

    /// 旋转后的坐标 → 形状坐标（命中检测、拖手柄时用）。
    pub fn unrot_pt(&self, p: Pt) -> Pt {
        rotate_pt(p, self.center(), -self.rot)
    }
}

/// 正在绘制中的标注。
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

/// 图层顺序的调整方向（数组末尾 = 最上层，画在最上面、也最先被点中）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerMove {
    /// 上移一层
    Forward,
    /// 下移一层
    Backward,
    /// 置于顶层
    Front,
    /// 置于底层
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
/// 标注集合与当前工具状态。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnnotStore {
    pub items: Vec<Annotation>,
    #[serde(default = "default_tool")]
    pub tool: Tool,
    /// 当前编辑的样式（跟随选中的标注）。
    pub style: Style,
    /// 新建标注使用的默认样式（可由「存为默认」更新）。
    #[serde(default)]
    pub default_style: Style,
    /// 自动编号设置（序号标注）
    #[serde(default)]
    pub seq: SeqConfig,
    #[serde(default)]
    pub selected: Option<u64>,
    /// 多选集合（含 `selected`）；单选时只有它自己
    #[serde(skip)]
    pub multi: std::collections::BTreeSet<u64>,
    #[serde(default = "default_subsel")]
    pub sub: SubSel,
    #[serde(default)]
    pub draft: Option<Draft>,

    /// 被本程序"接管"（改过）或删掉的 PDF 自带标注：`(页, /Annots 下标)`。
    ///
    /// 改过/删掉的标注写进项目文件（用户标注），原件在这里记一笔，
    /// 下次打开就不再从 PDF 里导入它——否则同一处会叠两份。
    #[serde(default)]
    pub hidden_pdf: std::collections::BTreeSet<(usize, usize)>,
    /// 运行时映射：标注 id → `(页, /Annots 下标)`。不写文件（接管时已落到 hidden_pdf）。
    #[serde(skip)]
    pdf_slots: std::collections::HashMap<u64, (usize, usize)>,

    /// 图纸比例尺（1 个 PDF 点 = 多少 mm 实际）
    #[serde(default)]
    pub scale: ScaleCal,
    /// 测量显示单位
    #[serde(default = "default_measure_unit")]
    pub measure_unit: MeasureUnit,
    #[serde(default)]
    next_id: u64,
    /// 撤销栈（快照），`#[serde(skip)]`：不写入项目文件
    #[serde(skip)]
    pub(super) undo: Vec<AnnotStore>,
    #[serde(skip)]
    redo: Vec<AnnotStore>,
    /// 样式编辑去抖：最近一次推栈的 (id, 时刻)
    #[serde(skip)]
    style_undo_key: Option<(u64, std::time::Instant)>,
}

impl AnnotStore {
    /// 当前状态快照（不含撤销栈本身）。
    fn snap(&self) -> AnnotStore {
        self.state_clone()
    }

    /// 只拷文档状态，不拷撤销/重做栈。
    ///
    /// `#[derive(Clone)]` 会把 `undo`/`redo` 也深拷一遍；栈满 60 层时一次克隆
    /// 要多拷 60 份快照（实测 2 ms / 3 MB）。快照与导出两边都要求历史栈为空，
    /// 所以逐字段拷其余字段、历史栈直接给 `Vec::new()`。
    fn state_clone(&self) -> AnnotStore {
        AnnotStore {
            items: self.items.clone(),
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
        }
    }

    /// 在**改动之前**调用：把当前状态压入撤销栈。
    /// 与栈顶完全相同的快照会被忽略（例如只是点了一下顶点、没真的移动）。
    pub fn push_undo(&mut self) {
        let h = self.structural_hash();
        if let Some(top) = self.undo.last() {
            if top.structural_hash() == h {
                return;
            }
        }
        self.undo.push(self.snap());
        if self.undo.len() > 60 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// 样式编辑专用：同一目标 1.2 秒内的连续修改只记一次。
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
        // 当前状态进 redo；注意 `*self = prev` 会清掉两个栈，必须先取出来再放回
        let cur = self.snap();
        let undo = std::mem::take(&mut self.undo);
        let mut redo = std::mem::take(&mut self.redo);
        *self = prev;
        self.undo = undo;
        redo.push(cur);
        self.redo = redo;
        self.clear_selection();
        self.draft = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let cur = self.snap();
        let mut undo = std::mem::take(&mut self.undo);
        let redo = std::mem::take(&mut self.redo);
        *self = next;
        undo.push(cur);
        self.undo = undo;
        self.redo = redo;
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
        }
    }

    /// 自动编号：参与编号的文字/标签各是第几号。
    ///
    /// 编号**不存进标注**，每次按当前设置算出来——删一条、拖一条，号自己就接上，
    /// 不需要用户手动重排。返回空表表示编号关着。
    pub fn seq_numbers(&self) -> std::collections::HashMap<u64, u32> {
        seq_numbers_for(&self.items, &self.seq)
    }

    /// 这一条带序号的实际文字（编号关着 / 这条不参与编号时就是原文）。
    pub fn display_text(
        &self,
        a: &Annotation,
        nums: &std::collections::HashMap<u64, u32>,
    ) -> String {
        seq_text(a, &self.seq, nums)
    }

    /// 结构哈希：便宜地把「标注内容 + 样式 + 比例尺」压成一个数，
    /// 用来判断有没有改动（自动保存用）。
    /// 只看**用户自己的**标注（跳过 PDF 自带的），用于"有没有未保存的改动"。
    ///
    /// PDF 自带标注是懒加载的（翻到哪页读哪页），用 `structural_hash` 的话
    /// 光是多翻两页就会让哈希变化，误报"还没保存"。
    pub fn user_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x100000001b3);
        };
        // 复用的序列化缓冲：每帧都要算这个哈希，不能每条标注再开一个 String
        let mut buf: Vec<u8> = Vec::new();
        mix(self.scale.mm_per_pt.to_bits() as u64);
        mix(self.measure_unit as u64);
        // 编号设置也是文档内容的一部分：改了就该触发自动保存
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
            // 样式/内容：用序列化数据算，加了新字段也不会漏（字节与 to_string 一致）
            buf.clear();
            if serde_json::to_writer(&mut buf, &(&a.style, &a.shape, &a.content)).is_ok() {
                for b in &buf {
                    mix(*b as u64);
                }
            }
        }
        h
    }

    /// 逐页读取 PDF 自带的标注（懒加载用：翻到哪页读哪页）。
    /// 读某页 PDF 自带的标注。返回 `true` 表示真的读过（`false` = PDFium 正忙，
    /// 调用方下一帧再试）。
    pub fn load_page_from_pdf(
        &mut self,
        doc: &PdfDocument<'_>,
        page_idx: usize,
        infos: Option<&PageAnnots>,
        disp_size: (f32, f32),
    ) -> bool {
        // PDFium 不是线程安全的（见 pdfguard）：主线程只 try，拿不到就放弃这次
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
            // 这一条已经被用户改过/删过：以项目文件里的版本为准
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
            // 边框/填充开关也算结构变化（否则改了框线颜色也不进撤销、不算待保存）
            mix(a.style.text_frame as u64);
            mix(a.style.text_font.as_index() as u64);
            mix(a.style.len_meters as u64);
            mix(a.style.fill.map(|f| f[0] as u64).unwrap_or(0) * 31 + a.style.fill_alpha as u64);
            if let Some(t) = a.shape.text() {
                for b in t.bytes() {
                    mix(b as u64);
                }
            }
        }
        h
    }

    /// 序列化成项目文件（JSON）。只保存用户标注（from_pdf=false）与比例尺。
    pub fn to_project_json(&self) -> String {
        // 导出不含撤销/重做栈（`#[serde(skip)]`），所以用 state_clone
        let mut out = self.state_clone();
        // PDF 导入的标注每次打开都会重新读取，不写入文件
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
        // 保证新 id 不会和已有标注撞车
        let max_id = store.items.iter().map(|a| a.id).max().unwrap_or(0);
        store.next_id = store.next_id.max(max_id + 1);
        Ok(store)
    }

    /// 从项目文件加载（用户标注 + 比例尺）。文件不存在返回 Err，调用方静默忽略即可。
    /// 超过 32MB 的侧车直接拒绝，避免一个坏文件把内存拖死。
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
        });
        id
    }

    pub fn delete_selected(&mut self) -> bool {
        let ids = self.selected_ids();
        if ids.is_empty() {
            return false;
        }
        // PDF 自带的标注删掉后要记一笔，否则重新打开又从 PDF 导进来
        for id in &ids {
            if let Some(slot) = self.pdf_slots.get(id).copied() {
                self.hidden_pdf.insert(slot);
            }
        }
        let before = self.items.len();
        self.items.retain(|a| !ids.contains(&a.id));
        let changed = self.items.len() != before;
        if changed {
            self.clear_selection();
        }
        changed
    }

    pub fn clear_user(&mut self) {
        // 接管过的原件也一起放出来，否则"清空"之后它们就永远看不见了
        self.hidden_pdf.clear();
        self.items.retain(|a| a.from_pdf);
        self.selected = None;
        self.sub = SubSel::None;
        self.draft = None;
    }

    /// 当前所有选中的 id（多选优先，没多选就取 selected）。
    pub fn selected_ids(&self) -> Vec<u64> {
        if !self.multi.is_empty() {
            return self.multi.iter().copied().collect();
        }
        self.selected.into_iter().collect()
    }

    /// 单选（清空多选）。
    pub fn select_only(&mut self, id: u64) {
        self.multi.clear();
        self.multi.insert(id);
        self.selected = Some(id);
    }

    /// Shift+点击：切换某个标注是否在多选里。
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

    /// 能不能再往这个方向挪（已经到顶/到底就 false）。
    /// 先问一句再改，是为了不白白压一次撤销栈。
    pub fn can_reorder(&self, ids: &[u64], dir: LayerMove) -> bool {
        let sel: std::collections::HashSet<u64> = ids.iter().copied().collect();
        if sel.is_empty() || self.items.is_empty() {
            return false;
        }
        let picked: Vec<bool> = self.items.iter().map(|a| sel.contains(&a.id)).collect();
        let n = picked.len();
        match dir {
            // 后面还有不选中的 → 还能往上
            LayerMove::Forward => {
                (0..n.saturating_sub(1)).any(|i| picked[i] && !picked[i + 1])
            }
            // 前面还有不选中的 → 还能往下
            LayerMove::Backward => (1..n).any(|i| picked[i] && !picked[i - 1]),
            // 有选中项上面还压着别人 → 还能提到最上面（已经在最上层就是 false）
            LayerMove::Front => (0..n).any(|i| picked[i] && picked[i + 1..].iter().any(|p| !*p)),
            // 有选中项下面还垫着别人 → 还能压到最下面
            LayerMove::Back => (0..n).any(|i| !picked[i] && picked[i + 1..].iter().any(|p| *p)),
        }
    }

    /// 调整图层顺序（数组末尾 = 最上层）。多选时保持它们之间的相对顺序。
    /// 返回是否真的变了（没变就不要记撤销）。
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
                // 从后往前：每一块选中的标注整体往上挪一格，不会在整叠里自相残杀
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
        self.items.iter().map(|a| a.id).collect::<Vec<u64>>() != before
    }

    pub fn get(&self, id: u64) -> Option<&Annotation> {
        self.items.iter().find(|a| a.id == id)
    }

    /// 可变访问 = "要改了"：PDF 自带的标注在这一刻被**接管**——
    /// 转成用户标注（会写进项目文件），同时把 PDF 里那条原件记进 hidden_pdf，
    /// 下次打开不会重复导入。撤销栈里也含 hidden_pdf，撤销能一起复原。
    pub fn get_mut(&mut self, id: u64) -> Option<&mut Annotation> {
        let slot = self.pdf_slots.get(&id).copied();
        let a = self.items.iter_mut().find(|a| a.id == id)?;
        if a.from_pdf {
            a.from_pdf = false;
            if let Some(slot) = slot {
                self.hidden_pdf.insert(slot);
            }
        }
        Some(a)
    }

    pub fn apply_style_to_selected(&mut self) {
        let style = self.style.clone();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        // 只要有一个真的变了才压撤销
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

    /// 当前选中标注（可变）。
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

    /// 命中**所有**叠在同一位置的标注：最上层在前。
    ///
    /// 大框盖住小框时，`hit_test` 只会给出最上面那个，小框就永远点不到；
    /// 这里把整叠都列出来，交给「候选列表 / Alt+点击 轮换」去选。
    pub fn hit_test_all(&self, page: usize, pt: Pt, tolerance: f32) -> Vec<u64> {
        self.items
            .iter()
            .rev()
            .filter(|a| a.page == page && a.visible && !a.locked)
            .filter(|a| shape_hit(&a.shape, a.style.font_size, a.unrot_pt(pt), tolerance))
            .map(|a| a.id)
            .collect()
    }

    /// 旋转手柄在形状坐标里的位置：包围盒上边中点再往上一点（PDF 单位）。
    /// 屏幕距离由调用方决定，传进来一个 PDF 单位的偏移。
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

    /// 命中边中点手柄。返回 (id, edge_idx, 是否弧线)。
    /// 直线边的手柄用于「单击插点」，弧线边的手柄用于「拖动调曲率」。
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

    /// 命中边线本身（用于选中某条边）。返回最近边的 (id, edge_idx)。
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

    /// 从 PDF 文档读取全部现有标注。
    pub fn load_from_pdf(&mut self, doc: &PdfDocument<'_>) {
        let page_count = doc.pages().len();
        for page_idx in 0..page_count {
            let Ok(page) = doc.pages().get(page_idx) else {
                continue;
            };
            for annot in page.annotations().iter() {
                let sz = (
                    page.width().value,
                    page.height().value,
                );
                if let Some(a) =
                    convert_pdf_annotation(page_idx as usize, &annot, None, 0, sz)
                {
                    let id = self.alloc_id();
                    self.items.push(Annotation { id, ..a });
                }
            }
        }
    }
}

impl Default for AnnotStore {
    fn default() -> Self {
        Self::new()
    }
}
