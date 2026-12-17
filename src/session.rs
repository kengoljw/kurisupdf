//! 上次会话：崩溃/强杀后恢复标签页、页码、缩放。
//! 存 `%TEMP%`（一次性恢复信息，程序目录可能只读）；靠 `clean` 标志判断是否正常退出。

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// 上次是否正常关窗退出
    #[serde(default)]
    pub clean: bool,
    #[serde(default)]
    pub tabs: Vec<SessionTab>,
    #[serde(default)]
    pub active: usize,
}

/// 单个标签页的恢复状态。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionTab {
    pub path: String,
    #[serde(default)]
    pub page: usize,
    /// 缩放（每 PDF 点多少屏幕像素）
    #[serde(default)]
    pub zoom: f32,
    #[serde(default)]
    pub scroll_y: f32,
    #[serde(default)]
    pub offset: (f32, f32),
    #[serde(default)]
    pub rotation: i16,
}

pub fn path() -> std::path::PathBuf {
    std::env::temp_dir().join("kurisupdf-session.json")
}

/// 读上次会话；缺失或损坏都当没有，不阻止启动。
#[allow(dead_code)]
pub fn load() -> Option<Session> {
    load_from(&path())
}

fn load_from(p: &std::path::Path) -> Option<Session> {
    let text = std::fs::read_to_string(p).ok()?;
    serde_json::from_str::<Session>(&text).ok()
}

/// 写会话：先写临时文件再重命名，避免半截 JSON。
pub fn save(session: &Session) -> std::io::Result<()> {
    save_to(&path(), session)
}

fn save_to(final_path: &std::path::Path, session: &Session) -> std::io::Result<()> {
    let tmp = final_path.with_extension(format!("json.{}", std::process::id()));
    let text = serde_json::to_string(session)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(&tmp, text)?;
    // Windows rename 不能覆盖已存在目标，先删旧文件
    let _ = std::fs::remove_file(&final_path);
    std::fs::rename(&tmp, &final_path)
}

/// 未正常退出且文件仍在时返回可恢复标签；已删/移走的文件跳过。
pub fn recoverable() -> Option<Session> {
    recoverable_from(&path())
}

fn recoverable_from(p: &std::path::Path) -> Option<Session> {
    let session = load_from(p)?;
    if session.clean {
        return None;
    }
    let mut tabs: Vec<SessionTab> = session
        .tabs
        .into_iter()
        .filter(|t| !t.path.is_empty() && std::path::Path::new(&t.path).exists())
        .collect();
    if tabs.is_empty() {
        return None;
    }
    let active = session.active.min(tabs.len().saturating_sub(1));
    tabs.shrink_to_fit();
    Some(Session {
        clean: false,
        tabs,
        active,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(s: &Session) -> Session {
        let text = serde_json::to_string(s).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn session_roundtrips_through_json() {
        let s = Session {
            clean: false,
            tabs: vec![SessionTab {
                path: "C:/drawings/L116.pdf".into(),
                page: 3,
                zoom: 2.5,
                scroll_y: 120.0,
                offset: (4.0, -8.0),
                rotation: 90,
            }],
            active: 0,
        };
        let back = roundtrip(&s);
        assert_eq!(back, s);
        // 非整数缩放也要原样恢复
        assert!((back.tabs[0].zoom - 2.5).abs() < 1e-6);
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("kurisu_sess_{}_{}", std::process::id(), name))
    }

    #[test]
    fn clean_exit_is_not_recovered() {
        let p = tmp("clean.json");
        let pdf = tmp("clean.pdf");
        std::fs::write(&pdf, b"%PDF-1.4").unwrap();
        save_to(
            &p,
            &Session {
                clean: true,
                tabs: vec![SessionTab {
                    path: pdf.display().to_string(),
                    ..Default::default()
                }],
                active: 0,
            },
        )
        .unwrap();
        assert!(recoverable_from(&p).is_none(), "正常退出不该弹恢复");
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&pdf);
    }

    #[test]
    fn unclean_exit_restores_only_existing_files() {
        let p = tmp("unclean.json");
        let alive = tmp("alive.pdf");
        let gone = tmp("gone.pdf");
        std::fs::write(&alive, b"%PDF-1.4").unwrap();
        let _ = std::fs::remove_file(&gone);
        save_to(
            &p,
            &Session {
                clean: false,
                tabs: vec![
                    SessionTab {
                        path: gone.display().to_string(),
                        ..Default::default()
                    },
                    SessionTab {
                        path: alive.display().to_string(),
                        page: 4,
                        zoom: 2.0,
                        ..Default::default()
                    },
                ],
                active: 1,
            },
        )
        .unwrap();
        let got = recoverable_from(&p).expect("应该能恢复");
        assert_eq!(got.tabs.len(), 1, "文件没了的标签不恢复");
        assert_eq!(got.tabs[0].page, 4);
        assert!((got.tabs[0].zoom - 2.0).abs() < 1e-6);
        assert_eq!(got.active, 0, "活动标签要收窄到有效范围");
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&alive);
    }

    #[test]
    fn broken_session_file_never_blocks_startup() {
        let p = tmp("broken.json");
        std::fs::write(&p, b"{ this is not json").unwrap();
        assert!(recoverable_from(&p).is_none());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn unknown_fields_and_missing_ones_do_not_break_loading() {
        // 兼容缺字段的旧会话，不能阻止启动
        let text = r#"{"clean":false,"tabs":[{"path":"a.pdf"}]}"#;
        let s: Session = serde_json::from_str(text).unwrap();
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.tabs[0].page, 0);
        assert_eq!(s.tabs[0].rotation, 0);
    }
}
