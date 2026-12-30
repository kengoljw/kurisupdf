#!/usr/bin/env python3
"""判据脚本：check_DOCIMPORT-VECTOR.py
退出码：0 = 通过；1 = 有断言失败；2 = 未查/缺文件。用法：--json 输出 JSON。
"""
import json
import re
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8")
ROOT = Path(__file__).resolve().parent.parent
DOC = ROOT / "docs" / "roadmap-vector-import.md"
MAIN = ROOT / "docs" / "roadmap.md"
G5 = ROOT / "docs" / "dev-roadmap-g5.md"
DENY = ROOT / "deny.toml"
HEAD = ["topic: DOCIMPORT-VECTOR", "触发：", "复检：90 天"]


def checks():
    if not DOC.exists():
        return None, "缺少 docs/roadmap-vector-import.md"
    text = DOC.read_text(encoding="utf-8")
    first = [l.strip() for l in text.splitlines()[:5]]
    for h in HEAD:
        if not any(l.startswith(h) for l in first):
            return None, f"文档头缺固定行：{h}"
    for anchor in ["15.1", "15.4", "V0", "MPL-2.0", "回滚", "八环自证", "暂缓"]:
        if anchor not in text:
            return None, f"缺锚点：{anchor}"
    if "AGPL" not in text or "进程外" not in text:
        return None, "许可证红线（EPS Ghostscript 须进程外）未写明"
    if MAIN.exists():
        main_text = MAIN.read_text(encoding="utf-8")
        if "roadmap-vector-import.md" not in main_text:
            return None, "主 roadmap.md 缺本路线图指针"
        if "15.1–15.13" not in main_text:
            return None, "主 roadmap.md 缺 15.x 阶段登记"
    else:
        return None, "主 roadmap.md 不存在"
    if G5.exists():
        g5_text = G5.read_text(encoding="utf-8")
        if "roadmap-vector-import.md" not in g5_text or "P9" not in g5_text:
            return None, "dev-roadmap-g5.md 缺 P9 / 矢量路线图指针（合并未落地）"
    else:
        return None, "dev-roadmap-g5.md 不存在（合并目标缺失）"
    if DENY.exists():
        allow = DENY.read_text(encoding="utf-8")
        if '"MPL-2.0"' not in allow:
            return None, "deny.toml 未放行 MPL-2.0（SVG 依赖许可证）"
    else:
        return None, "deny.toml 不存在"
    if "AGPL" in allow and re.search(r'"AGPL', allow):
        return None, "deny.toml 误放行 AGPL"
    return True, "全部通过"


def main():
    ok, msg = checks()
    passed = ok is True
    result = {
        "topic": "DOCIMPORT-VECTOR",
        "passed": passed,
        "checked": ok is not None,
        "message": msg,
    }
    if "--json" in sys.argv:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print(("PASS" if passed else ("FAIL" if ok is not None else "UNCHECKED")) + f": {msg}")
    sys.exit(0 if passed else (1 if ok is not None else 2))


if __name__ == "__main__":
    main()
