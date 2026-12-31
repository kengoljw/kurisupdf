#!/usr/bin/env python3
"""kurisupdf 打包脚本（Python 版，加速并行版）。

用法: python scripts/package.py [--skip-selftest] [--skip-zip] [--skip-dist-shot]
入口 scripts/package.ps1 会转发这些开关。
"""
from __future__ import annotations

import argparse
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
import zipfile

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist" / "KURISUpdf"
RELEASE_EXE = ROOT / "target" / "release" / "kurisupdf.exe"
STAGE = ROOT / "target" / "package-dist-stage"
STAGE_ZIP = ROOT / "target" / "package-dist-stage.zip"
ZIP_PATH = ROOT / "dist" / "KURISUpdf-win-x64.zip"

try:
    sys.stdout.reconfigure(errors="replace")
    sys.stderr.reconfigure(errors="replace")
except Exception:
    pass


class BuildError(RuntimeError):
    pass


def log(msg: str) -> None:
    print(msg, flush=True)


def run_capture(cmd: list[str], *, check: bool = False, timeout: float | None = None) -> subprocess.CompletedProcess[str]:
    r = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    if check and r.returncode != 0:
        raise BuildError(f"命令失败 ({r.returncode}): {' '.join(cmd)}\n{r.stdout[-1500:]}\n{r.stderr[-1500:]}")
    return r


def cargo_test_no_run() -> list[str]:
    r = run_capture(["cargo", "test", "--no-run", "--message-format=json"])
    if r.returncode != 0:
        raise BuildError(f"测试构建失败:\n{r.stdout[-1500:]}\n{r.stderr[-1500:]}")
    exes: dict[str, str] = {}
    for line in r.stdout.splitlines():
        try:
            m = json.loads(line)
        except Exception:
            continue
        if m.get("reason") == "compiler-artifact" and m.get("executable") and m.get("profile", {}).get("test"):
            kinds = m.get("target", {}).get("kind", [])
            if "lib" in kinds:
                exes["lib"] = m["executable"]
            elif "bin" in kinds:
                exes["bin"] = m["executable"]
    if "lib" not in exes or "bin" not in exes:
        raise BuildError(f"找不到测试可执行文件: {exes}")
    return [exes["lib"], exes["bin"]]


def _start_test(exe: str, threads: int = 2) -> subprocess.Popen[str]:
    return subprocess.Popen(
        [exe, "--test-threads", str(threads), "--quiet"],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
    )


def start_unit_tests(test_exes: list[str]) -> list[tuple[str, subprocess.Popen[str]]]:
    # 2 核机器上两个测试二进制并发会互相抢 CPU（实测 20s 变 30s），这里保持顺序启动。
    procs = []
    for exe in test_exes:
        procs.append((exe, _start_test(exe)))
    return procs


def finish_unit_tests(procs: list[tuple[str, subprocess.Popen[str]]]) -> bool:
    ok = True
    for exe, p in procs:
        out, _ = p.communicate()
        lines = [ln.strip() for ln in (out or "").splitlines() if "test result:" in ln]
        for ln in lines:
            log("   " + ln)
        if not lines:
            log((out or "")[-1000:])
        if p.returncode != 0 or not lines or any("test result: ok" not in ln for ln in lines):
            ok = False
    return ok


def run_tests_sequential(test_exes: list[str]) -> bool:
    ok = True
    for exe in test_exes:
        p = _start_test(exe)
        if not finish_unit_tests([(exe, p)]):
            ok = False
    return ok


# ---- 外部剪贴板核对（ctypes，避免每次起 PowerShell） ----
_user32 = ctypes.windll.user32
_kernel32 = ctypes.windll.kernel32
_user32.OpenClipboard.argtypes = [wintypes.HWND]
_user32.OpenClipboard.restype = wintypes.BOOL
_user32.GetClipboardData.argtypes = [wintypes.UINT]
_user32.GetClipboardData.restype = wintypes.HANDLE
_user32.SetClipboardData.argtypes = [wintypes.UINT, wintypes.HANDLE]
_user32.SetClipboardData.restype = wintypes.HANDLE
_user32.EmptyClipboard.restype = wintypes.BOOL
_user32.CloseClipboard.restype = wintypes.BOOL
_user32.IsClipboardFormatAvailable.argtypes = [wintypes.UINT]
_user32.IsClipboardFormatAvailable.restype = wintypes.BOOL
_kernel32.GlobalAlloc.argtypes = [wintypes.UINT, ctypes.c_size_t]
_kernel32.GlobalAlloc.restype = wintypes.HGLOBAL
_kernel32.GlobalLock.argtypes = [wintypes.HGLOBAL]
_kernel32.GlobalLock.restype = ctypes.c_void_p
_kernel32.GlobalUnlock.argtypes = [wintypes.HGLOBAL]
_kernel32.GlobalUnlock.restype = wintypes.BOOL
_CF_UNICODETEXT = 13


def clipboard_get() -> str | None:
    if not _user32.OpenClipboard(None):
        return None
    try:
        if not _user32.IsClipboardFormatAvailable(_CF_UNICODETEXT):
            return None
        h = _user32.GetClipboardData(_CF_UNICODETEXT)
        if not h:
            return None
        p = _kernel32.GlobalLock(h)
        if not p:
            return None
        try:
            return ctypes.wstring_at(p)
        finally:
            _kernel32.GlobalUnlock(h)
    finally:
        _user32.CloseClipboard()


def clipboard_set(text: str) -> bool:
    data = (text + "\0").encode("utf-16-le")
    if not _user32.OpenClipboard(None):
        return False
    try:
        if not _user32.EmptyClipboard():
            return False
        h = _kernel32.GlobalAlloc(0x0002, len(data))
        if not h:
            return False
        p = _kernel32.GlobalLock(h)
        if not p:
            return False
        ctypes.memmove(p, data, len(data))
        _kernel32.GlobalUnlock(h)
        return bool(_user32.SetClipboardData(_CF_UNICODETEXT, h))
    finally:
        _user32.CloseClipboard()


def clipboard_clear() -> bool:
    if not _user32.OpenClipboard(None):
        return False
    try:
        return bool(_user32.EmptyClipboard())
    finally:
        _user32.CloseClipboard()


def run_boundary_selftest(bin_test_exe: str) -> bool:
    """跑独立测试里的系统边界自检，并用外部方式核对剪贴板标记。"""
    marker = "KURISU_SELFTEST_OK"
    clip_usable = False
    prev_clip: str | None = None
    try:
        prev_clip = clipboard_get()
        clip_usable = clipboard_set("SELFTEST_PROBE") and clipboard_get() == "SELFTEST_PROBE"
    except Exception:
        clip_usable = False
    if clip_usable:
        clipboard_set("SELFTEST_SENTINEL")
    else:
        log("   [跳过] 系统剪贴板当前不可访问（屏幕锁定或被其他程序独占）")

    out_ok = False
    try:
        r = run_capture([bin_test_exe, "--ignored", "--nocapture", "selftest_boundaries"], timeout=120)
        out = r.stdout + r.stderr
        for ln in out.splitlines():
            if "SELFTEST" in ln:
                log("   " + ln.strip())
        out_ok = r.returncode == 0 and "SELFTEST PASS" in out

        if clip_usable:
            got = clipboard_get()
            if got == marker:
                log(f"   剪贴板核对通过：{got}")
            else:
                log(f"   剪贴板没有收到标记（实际：{got!r}）")
                out_ok = False
    finally:
        if clip_usable:
            if prev_clip:
                clipboard_set(prev_clip)
            else:
                clipboard_clear()
    return out_ok


def stage_dist(skip_dist_shot: bool) -> None:
    log("[2/5] 准备目录")
    if STAGE.exists():
        shutil.rmtree(STAGE)
    STAGE.mkdir(parents=True)
    log("[3/5] 拷贝程序与依赖")
    shutil.copy2(RELEASE_EXE, STAGE / "kurisupdf.exe")
    ico = ROOT / "assets" / "icon.ico"
    if ico.exists():
        shutil.copy2(ico, STAGE / "kurisupdf.ico")
    dll = ROOT / "lib" / "bin" / "pdfium.dll"
    if dll.exists():
        shutil.copy2(dll, STAGE / "pdfium.dll")
        log("   已包含 pdfium.dll")
    else:
        log("   警告：lib\\bin\\pdfium.dll 不存在，打包后将无法渲染")
    fonts = ROOT / "fonts"
    if fonts.exists():
        shutil.copytree(fonts, STAGE / "fonts")
        log("   已包含 fonts/")
    for name in ("LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.md"):
        f = ROOT / name
        if f.exists():
            shutil.copy2(f, STAGE / name)
    log("   已包含 LICENSE / NOTICE / THIRD-PARTY-NOTICES.md")

    if skip_dist_shot:
        log("[4/5] 自验收（dist 截图已跳过）")
        return
    log("[4/5] 自验收（dist 版截图）")
    shot = STAGE / "selftest.png"
    env = os.environ.copy()
    env["KURISU_SNAPSHOT"] = str(shot)
    pdf = ROOT / "test_bookmarks.pdf"
    if pdf.exists():
        subprocess.run(
            [str(STAGE / "kurisupdf.exe"), str(pdf)],
            cwd=ROOT,
            env=env,
            timeout=120,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        if shot.exists() and shot.stat().st_size >= 5000:
            log(f"   截图 OK（{shot.stat().st_size} 字节）")
            shot.unlink()
        else:
            raise BuildError("打包后的程序没有生成有效截图")
    else:
        log("   跳过截图：没有测试用 PDF")


def build_stage_zip(skip_zip: bool) -> None:
    if skip_zip:
        return
    log("[5/5] 生成 zip")
    if STAGE_ZIP.exists():
        STAGE_ZIP.unlink()
    with zipfile.ZipFile(STAGE_ZIP, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
        base = STAGE.resolve()
        for b, _dirs, files in os.walk(base):
            for f in files:
                p = Path(b) / f
                z.write(p, p.relative_to(base).as_posix())


def commit_dist(skip_zip: bool) -> None:
    log("[2/5] 发布 dist")
    DIST.parent.mkdir(parents=True, exist_ok=True)
    if DIST.exists():
        shutil.rmtree(DIST)
    os.replace(STAGE, DIST)
    if skip_zip:
        log("[5/5] 生成 zip（已跳过）")
        return
    if ZIP_PATH.exists():
        ZIP_PATH.unlink()
    os.replace(STAGE_ZIP, ZIP_PATH)
    size = ZIP_PATH.stat().st_size / (1024 * 1024)
    log(f"完成：{ZIP_PATH}（{size:.1f} MB）")


def package_main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--skip-selftest", action="store_true")
    ap.add_argument("--skip-zip", action="store_true")
    ap.add_argument("--skip-dist-shot", action="store_true")
    args = ap.parse_args(argv)
    t0 = time.time()
    os.chdir(ROOT)
    try:
        if args.skip_selftest:
            log("[0/5] 发布前自验收（已跳过）")
            log("[1/5] release 构建")
            r = run_capture(["cargo", "build", "--release"])
            if r.returncode != 0:
                raise BuildError(f"release 构建失败:\n{r.stdout[-1500:]}\n{r.stderr[-1500:]}")
            log("   release 完成")
            stage_dist(args.skip_dist_shot)
            build_stage_zip(args.skip_zip)
            commit_dist(args.skip_zip)
            log(f"完成，用时 {time.time() - t0:.1f}s")
            return 0

        log("[0/5] 发布前自验收（单测与 release 构建/dist 打包并行）")
        # 1) 先编译测试二进制（不要和 release 构建同时编译：两个 cargo 编译同 crate 会互相拖慢）
        log("   编译单元测试…")
        test_exes = cargo_test_no_run()
        exes = {"lib": test_exes[0], "bin": test_exes[1]}
        log(f"   测试编译完成（{time.time() - t0:.1f}s）")

        # 2) release 构建、lib 单测并行；随后 bin 单测与 release 收尾、dist 暂存截图+zip 并行
        p_rel = subprocess.Popen(
            ["cargo", "build", "--release"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            encoding="utf-8", errors="replace",
        )
        log("[0/5] 运行单元测试（与 release 构建 / dist 打包并行）")
        if not run_tests_sequential([exes["lib"]]):
            p_rel.kill()
            raise BuildError("单元测试失败")
        bin_test = _start_test(exes["bin"])
        out_rel, err_rel = p_rel.communicate()
        if p_rel.returncode != 0:
            bin_test.kill()
            raise BuildError(f"release 构建失败:\n{out_rel[-1500:]}\n{err_rel[-1500:]}")
        stage_err: Exception | None = None
        try:
            stage_dist(args.skip_dist_shot)
            build_stage_zip(args.skip_zip)
        except Exception as e:
            stage_err = e
        if not finish_unit_tests([(exes["bin"], bin_test)]):
            raise BuildError("单元测试失败")
        if stage_err:
            raise stage_err

        # 3) 单测结束后再做剪贴板边界自检，避免和剪贴板单测抢资源
        if not run_boundary_selftest(exes["bin"]):
            raise BuildError("系统边界自检失败")

        # 4) 测试通过后才发布暂存目录，失败时不污染 dist
        commit_dist(args.skip_zip)
        log(f"完成，用时 {time.time() - t0:.1f}s")
        return 0
    except BuildError as e:
        log(f"打包失败：{e}")
        return 1


if __name__ == "__main__":
    raise SystemExit(package_main())
