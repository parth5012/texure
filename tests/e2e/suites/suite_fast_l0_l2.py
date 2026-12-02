"""L0-L2 static/unit/fake-bridge orchestrator + full Gradle release leak & instrumentation."""

from __future__ import annotations

import shutil

from harness.adb import run_cmd
from harness.models import CaseSpec, E2EContext, Tier
from suites import SkipCase


def _gradle_cmd(ctx: E2EContext, *tasks: str) -> list[str]:
    wrapper = "gradlew.bat" if ctx.is_windows else "./gradlew"
    return [str(ctx.repo_root / "android" / wrapper), "--no-daemon", *tasks]


def case_rust_l0_l2_gate(ctx: E2EContext) -> None:
    """Run Rust L0 texure-lint, core crate unit tests, and L2 texure-blackbox --target all sequentially."""
    rust_steps: list[tuple[str, list[str]]] = [
        ("texure-lint", ["cargo", "run", "--offline", "-p", "texure-lint"]),
        (
            "cargo-test",
            [
                "cargo",
                "test",
                "--offline",
                "-p",
                "texure-contract",
                "-p",
                "texure-server",
                "-p",
                "texure-blackbox",
                "-p",
                "texure-lint",
            ],
        ),
        ("texure-blackbox", ["cargo", "run", "--offline", "-p", "texure-blackbox", "--", "--target", "all"]),
    ]

    failures: list[str] = []
    for name, cmd in rust_steps:
        res = run_cmd(cmd, timeout=300, cwd=ctx.repo_root)
        if res.returncode != 0:
            tail = (res.stdout + "\n" + res.stderr)[-800:]
            failures.append(f"{name} exited {res.returncode}: {tail}")
    if failures:
        raise AssertionError("Rust L0-L2 gate failures:\n" + "\n---\n".join(failures))


def case_companion_vitest(ctx: E2EContext) -> None:
    """Run Companion Vitest suite, reporting SKIP explicitly if vitest/pnpm is unavailable."""
    companion_dir = ctx.repo_root / "companion"
    vitest_bin = companion_dir / "node_modules" / ".bin" / ("vitest.cmd" if ctx.is_windows else "vitest")
    if vitest_bin.exists():
        cmd = [str(vitest_bin), "run"]
    else:
        pnpm = shutil.which("pnpm")
        if not pnpm:
            raise SkipCase("neither local companion vitest binary nor pnpm is available")
        cmd = [pnpm, "test"]

    res = run_cmd(cmd, timeout=300, cwd=companion_dir)
    if res.returncode != 0:
        raise AssertionError(f"companion-vitest exited {res.returncode}: {(res.stdout + res.stderr)[-800:]}")


def case_gradle_unit_and_release_leak(ctx: E2EContext) -> None:
    """Verify Gradle unit tests and Guardrail G1 (`assembleRelease` / zero bridge classes in release APK)."""
    if not (ctx.repo_root / "android").exists():
        raise SkipCase("android directory absent")
    cmd = _gradle_cmd(
        ctx,
        ":gradle-plugin:test",
        ":bridge:testDebugUnitTest",
        ":sample:testDebugUnitTest",
        ":sample:assembleRelease",
    )
    res = run_cmd(cmd, timeout=600, cwd=ctx.repo_root / "android")
    if res.returncode != 0:
        raise AssertionError(f"Gradle unit + assembleRelease failed:\n{(res.stdout + res.stderr)[-1200:]}")


def case_gradle_connected_android_test(ctx: E2EContext) -> None:
    """Run Android instrumentation suite `:sample:connectedDebugAndroidTest` on target serial."""
    if not ctx.serial:
        raise SkipCase("connectedDebugAndroidTest requires a live Android device")
    cmd = _gradle_cmd(ctx, ":sample:connectedDebugAndroidTest")
    res = run_cmd(
        cmd,
        timeout=600,
        cwd=ctx.repo_root / "android",
        env={"ANDROID_SERIAL": ctx.serial},
    )
    if res.returncode != 0:
        raise AssertionError(f"connectedDebugAndroidTest failed:\n{(res.stdout + res.stderr)[-1200:]}")


CASES: list[CaseSpec] = [
    CaseSpec(
        case_id="fast.l0_l2_rust_gate",
        suite="fast_l0_l2",
        tier=Tier.FAST,
        description="L0 texure-lint, L1 core Rust unit tests, and L2 blackbox (--target all)",
        features=("texure-lint", "rust-unit", "blackbox-all"),
        fn=case_rust_l0_l2_gate,
    ),
    CaseSpec(
        case_id="fast.companion_vitest",
        suite="fast_l0_l2",
        tier=Tier.FAST,
        description="Companion React dashboard Vitest suite",
        features=("companion-vitest",),
        fn=case_companion_vitest,
    ),
    CaseSpec(
        case_id="full.gradle_unit_and_g1_release_leak",
        suite="fast_l0_l2",
        tier=Tier.FULL,
        description="Gradle plugin/bridge/sample unit tests + :sample:assembleRelease G1 release leak check",
        features=("gradle-unit", "guardrail-g1-release-leak", "guardrail-g2-auto-init"),
        fn=case_gradle_unit_and_release_leak,
    ),
    CaseSpec(
        case_id="full.connected_android_instrumentation",
        suite="fast_l0_l2",
        tier=Tier.FULL,
        description="Android :sample:connectedDebugAndroidTest live device instrumentation suite",
        features=("asm-okhttp-weaving", "device-instrumentation"),
        requires_device=True,
        fn=case_gradle_connected_android_test,
    ),
]
