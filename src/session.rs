//! 上次会话：崩了/被强杀之后，把标签页、页码、缩放带回来。
//!
//! 放在 `%TEMP%` 而不是程序目录：这是**一次性的恢复信息**，不是用户数据。
//! 程序目录可能只读（装在 Program Files 里），而绿色软件也不该往旁边堆状态文件。
//!
//! 判断"上次没正常退出"只靠一个 `clean` 标志：启动时先写 `clean=false`，
//! 正常关窗时改写成 `clean=true`。进程被强杀、断电、pdfium 带着进程一起崩，
//! 都会停在 `false` —— 正是我们想恢复的那种情况。

use serde::{Deserialize, Serialize};

/// 整个会话快照。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// 上次是不是正常关窗退出
    #[serde(default)]
    pub clean: bool,
    #[serde(default)]
    pub tabs: Vec<SessionTab>,
    #[serde(default)]
    pub active: usize,
}

/// 一个标签页的"回来时应该长什么样"。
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
    /// 视图旋转（0/90/180/270）
    #[serde(default)]
    pub rotation: i16,
}

/// 会话文件路径。
pub fn path() -> std::path::PathBuf {
    std::env::temp_dir().join("kurisupdf-session.json")
}

/// 读上次会话；文件不在/坏了都当"没有"，绝不因此拦着程序启动。
#[allow(dead_code)]
pub fn load() -> Option<Session> {
    load_from(&path())
}

/// 读指定路径的会话（测试用，避免踩真实会话文件）。
fn load_from(p: &std::path::Path) -> Option<Session> {
    let text = std::fs::read_to_string(p).ok()?;
    serde_json::from_str::<Session>(&text).ok()
}

/// 写会话（先写临时文件再换名，避免崩在写一半时留下半截 JSON）。
pub fn save(session: &Session) -> std::io::Result<()> {
    save_to(&path(), session)
}

fn save_to(final_path: &std::path::Path, session: &Session) -> std::io::Result<()> {
    let tmp = final_path.with_extension(format!("json.{}", std::process::id()));
    let text = serde_json::to_string(session)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(&tmp, text)?;
    // Windows 上 rename 到已存在的目标会失败，先删掉旧的
    let _ = std::fs::remove_file(&final_path);
    std::fs::rename(&tmp, &final_path)
}

/// 上次没正常退出、而且那些文件还在——返回可恢复的标签。
///
/// 文件被删/被挪走的不算：恢复一个空标签页比不恢复更让人困惑。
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
        // 缩放到 2.5 这种非整数也要原样回来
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
        // 老版本写的会话（缺字段）要能读出来，不能因此拦着启动
        let text = r#"{"clean":false,"tabs":[{"path":"a.pdf"}]}"#;
        let s: Session = serde_json::from_str(text).unwrap();
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.tabs[0].page, 0);
        assert_eq!(s.tabs[0].rotation, 0);
    }
}
