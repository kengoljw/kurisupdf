#!/usr/bin/env python3
"""kurisupdf 自验收（Python 版）：测试编译/单测/系统边界自检/debug 截图。
打包请用 scripts/package.py（会并行处理 dist 版截图）。
"""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from package import (  # noqa: E402
    ROOT,
    BuildError,
    cargo_test_no_run,
    finish_unit_tests,
    log,
    run_boundary_selftest,
    start_unit_tests,
)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--skip-ui-snapshot", action="store_true")
    args = ap.parse_args(argv)
    t0 = time.time()
    os.chdir(ROOT)
    try:
        log("== 1. 构建测试 ==")
        exe_list = cargo_test_no_run()
        log("== 2. 单元测试 ==")
        from package import run_tests_sequential
        dbg = None
        if not args.skip_ui_snapshot:
            log("   （同时并行构建 debug GUI，用于回归截图）")
            dbg = subprocess.Popen(
                ["cargo", "build"], cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                text=True, encoding="utf-8", errors="replace",
            )
        if not run_tests_sequential(exe_list):
            if dbg:
                dbg.kill()
            raise BuildError("单元测试失败")
        if dbg:
            out, err = dbg.communicate()
            if dbg.returncode != 0:
                raise BuildError(f"debug 构建失败:\n{out[-1000:]}\n{err[-1000:]}")

        log("== 3. 自检（真实系统边界）==")
        if not run_boundary_selftest(exe_list[1]):
            raise BuildError("系统边界自检失败")

        if args.skip_ui_snapshot:
            log("== 4. 回归截图（已跳过）==")
        else:
            log("== 4. 回归截图（屏幕外、自动退出）==")
            shot = ROOT / "target" / "selftest_snapshot.png"
            if shot.exists():
                shot.unlink()
            env = os.environ.copy()
            env["KURISU_SNAPSHOT"] = str(shot)
            pdf = ROOT / "test_bookmarks.pdf"
            if pdf.exists():
                exe = ROOT / "target" / "debug" / "kurisupdf.exe"
                subprocess.run(
                    [str(exe), str(pdf)], cwd=ROOT, env=env, timeout=120,
                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
                if shot.exists() and shot.stat().st_size >= 5000:
                    log(f"   截图已生成：{shot}（{shot.stat().st_size} 字节）")
                else:
                    raise BuildError("没有生成有效回归截图")
            else:
                log("   跳过：没有测试用 PDF")
        log(f"[OK] 自验收全部通过（用时 {time.time() - t0:.1f}s）")
        return 0
    except BuildError as e:
        log(f"[FAIL] 自验收失败：{e}")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
