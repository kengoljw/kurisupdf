# CHANGELOG

## 2027-01-02 kurisu-ui合集迁移与验收
- **共享 UI 基础件**：接入 kurisu-ui crate（主题/图标共用），本地 `theme.rs`、`icons.rs`、`icons_data.rs` 删除。
  - CI: 增加 `kurisu-ui` checkout，确保 path 依赖可用。
- **功能集成进展（C-R1, C-R3）**
  - 详见 handoff/路线图及对应仓库提交。
- **交付验证**：Cargo/tidy 检查、编译、`cargo test -- --include-ignored`全通过。
