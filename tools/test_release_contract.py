"""Contract tests for the release pipeline (#165, #166).

Validates the YAML subset parser, fixture rendering, synthetic regressions,
and live repository compliance against `.github/workflows/ci.yml`,
`crates/texure-server/Cargo.toml`, and `docs/release-runbook.md`.
"""

from __future__ import annotations

import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS_DIR = Path(__file__).resolve().parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

from release_contract import (  # noqa: E402
    DEFAULT_REPO_ROOT,
    DEFAULT_TEMPLATE_PATH,
    WRITE_FIRST,
    YamlParseError,
    check_build_and_archives,
    check_cargo_publish_and_pin,
    check_checksum_step,
    check_release_targets,
    check_runbook_and_reference,
    check_upload_step,
    evaluate_release_contract,
    load_manifest,
    main as release_contract_main,
    parse_yaml_subset,
    render_release_body,
)


SAMPLE_COMPLIANT_CI_YML = """\
name: CI
on:
  push:
    branches: [main]
    tags: ['v*']
jobs:
  rust-test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
  release:
    name: Release Assets
    if: startsWith(github.ref, 'refs/tags/v')
    needs: [rust-test]
    runs-on: ${{ matrix.os }}
    strategy:
      fail-fast: false
      matrix:
        include:
          - os: ubuntu-latest
            target: x86_64-unknown-linux-gnu
            binary_name: texure-server
            asset_name: texure-server-${{ github.ref_name }}-x86_64-unknown-linux-gnu.tar.gz
          - os: ubuntu-latest
            target: aarch64-unknown-linux-gnu
            binary_name: texure-server
            asset_name: texure-server-${{ github.ref_name }}-aarch64-unknown-linux-gnu.tar.gz
          - os: windows-latest
            target: x86_64-pc-windows-msvc
            binary_name: texure-server.exe
            asset_name: texure-server-${{ github.ref_name }}-x86_64-pc-windows-msvc.zip
    steps:
      - uses: actions/checkout@v4
      - name: Build texure-server
        run: cargo build --release --locked --target ${{ matrix.target }} -p texure-server
  release-publish:
    name: Publish Release & Crates (docs/release-runbook.md)
    if: startsWith(github.ref, 'refs/tags/v')
    needs: [release]
    runs-on: ubuntu-latest
    steps:
      - name: Generate SHA256SUMS.txt
        run: |
          sha256sum texure-server-*.tar.gz texure-server-*.zip > SHA256SUMS.txt
      - name: Render release body & create GitHub Release
        env:
          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}
        run: |
          python3 -c "print('render')" > release-body.md
          gh release create "${{ github.ref_name }}" \\
            texure-server-*.tar.gz texure-server-*.zip SHA256SUMS.txt \\
            --generate-notes --notes-file release-body.md
      - name: Publish crates to crates.io
        env:
          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}
        run: |
          cargo publish -p texure-contract --locked
          cargo publish -p texure-server --locked
"""


SAMPLE_COMPLIANT_RUNBOOK = """\
# Texure Release Runbook

## 1. Overview & Release Matrix
Ships 3 targets.

## 2. Versioning & Contract Freeze Policy
SemVer policy.

## 3. Pre-flight Checklist
Verify CARGO_REGISTRY_TOKEN and crates.io ownership.

## 4. Cut a Release
Tag vX.Y.Z and push.

## 5. Automated CI Pipeline
Workflow builds, checksums, uploads, and publishes.

## 6. Post-Release Verification & Android `mavenLocal` Note
Verify binaries and mavenLocal.

## 7. Rollback & `cargo yank` Recovery
Use `cargo yank` if needed.
"""


class TestYamlSubsetParser(unittest.TestCase):
    """Unit tests for the stdlib-only YAML subset parser."""

    def test_mappings_sequences_flow_and_comments(self) -> None:
        doc = parse_yaml_subset(
            """\
# top comment
name: CI # inline comment
"on":
  push:
    branches: [main, 'release/*'] # flow list
    tags:
      - 'v*'
      - 'v1.*'
same_indent_seq:
- alpha
- beta
meta: {retries: 3, enabled: true, empty: null}
"""
        )
        self.assertEqual(doc["name"], "CI")
        self.assertEqual(doc["on"]["push"]["branches"], ["main", "release/*"])
        self.assertEqual(doc["on"]["push"]["tags"], ["v*", "v1.*"])
        self.assertEqual(doc["same_indent_seq"], ["alpha", "beta"])
        self.assertEqual(doc["meta"], {"retries": 3, "enabled": True, "empty": None})

    def test_multiline_literal_and_folded_blocks_preserve_hash(self) -> None:
        doc = parse_yaml_subset(
            """\
steps:
  - name: Literal block
    run: |
      # shell comment must remain intact
      echo "hello: world"

      echo done
  - name: Stripped literal
    run: |-
      line1
      line2
  - name: Folded block
    summary: >
      first line
      second line

      next paragraph
"""
        )
        steps = doc["steps"]
        self.assertEqual(len(steps), 3)
        self.assertIn("# shell comment must remain intact", steps[0]["run"])
        self.assertTrue(steps[0]["run"].endswith("\n"))
        self.assertEqual(steps[1]["run"], "line1\nline2")
        self.assertEqual(steps[2]["summary"], "first line second line\nnext paragraph\n")

    def test_rejects_duplicate_yaml_keys_in_all_mapping_paths(self) -> None:
        with self.assertRaises(YamlParseError):
            parse_yaml_subset("jobs:\n  release: 1\n  release: 2\n")
        with self.assertRaises(YamlParseError):
            parse_yaml_subset("steps:\n  - name: first\n    name: second\n")
        with self.assertRaises(YamlParseError):
            parse_yaml_subset("meta: {a: 1, a: 2}\n")

    def test_parses_live_ci_workflow_structurally(self) -> None:
        ci_text = (DEFAULT_REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        doc = parse_yaml_subset(ci_text)
        self.assertIsInstance(doc, dict)
        self.assertEqual(doc["name"], "CI")
        self.assertIn("release", doc["jobs"])
        matrix_include = doc["jobs"]["release"]["strategy"]["matrix"]["include"]
        self.assertEqual(len(matrix_include), 3)
        self.assertTrue(any("run" in step for step in doc["jobs"]["release"]["steps"]))
        self.assertIn("uses", doc["jobs"]["release"]["steps"][-1])
        self.assertIn("release-publish", doc["jobs"])

    def test_rejects_tab_indentation(self) -> None:
        with self.assertRaises(YamlParseError):
            parse_yaml_subset("jobs:\n\tlint:\n\t\truns-on: ubuntu-latest\n")


class TestReleaseFixturesAndValidator(unittest.TestCase):
    """Unit tests for fixtures, template rendering, and contract validator logic."""

    def test_write_first_registered_in_module_and_manifest(self) -> None:
        self.assertFalse(WRITE_FIRST)
        manifest = load_manifest()
        self.assertFalse(manifest["write_first"])
        self.assertEqual(
            manifest["required_targets"],
            [
                "x86_64-unknown-linux-gnu",
                "aarch64-unknown-linux-gnu",
                "x86_64-pc-windows-msvc",
            ],
        )
        self.assertEqual(manifest["forbidden_targets"], ["aarch64-apple-darwin"])
        self.assertEqual(len(manifest["required_runbook_sections"]), 7)

    def test_release_body_template_renders_required_sections(self) -> None:
        template_text = DEFAULT_TEMPLATE_PATH.read_text(encoding="utf-8")
        sample_version = "v0.1.0"
        sample_sums = "\n".join(
            [
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  texure-server-v0.1.0-x86_64-unknown-linux-gnu.tar.gz",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  texure-server-v0.1.0-aarch64-unknown-linux-gnu.tar.gz",
                "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  texure-server-v0.1.0-x86_64-pc-windows-msvc.zip",
            ]
        )
        rendered = render_release_body(template_text, sample_version, sample_sums)
        self.assertIn("## texure-server v0.1.0", rendered)
        self.assertIn("### Downloads", rendered)
        self.assertIn("### Verify Checksums", rendered)
        self.assertIn("### SHA256SUMS.txt", rendered)
        self.assertIn("cargo install texure-server --version 0.1.0 --locked", rendered)
        self.assertIn("sha256sum --ignore-missing -c SHA256SUMS.txt", rendered)
        self.assertIn("texure-server-v0.1.0-x86_64-unknown-linux-gnu.tar.gz", rendered)
        self.assertIn("texure-server-v0.1.0-aarch64-unknown-linux-gnu.tar.gz", rendered)
        self.assertIn("texure-server-v0.1.0-x86_64-pc-windows-msvc.zip", rendered)
        self.assertIn("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", rendered)
        self.assertIn("https://github.com/parth5012/texure/blob/v0.1.0/docs/release-runbook.md", rendered)
        self.assertNotIn("{{", rendered)

        with self.assertRaises(ValueError):
            render_release_body(template_text, "", sample_sums)
        with self.assertRaises(ValueError):
            render_release_body(template_text, sample_version, "   ")
        with self.assertRaises(ValueError):
            render_release_body("## {{VERSION}} {{CRATE_VERSION}}", sample_version, sample_sums)

    def test_render_body_cli_writes_output_file(self) -> None:
        sample_sums = "\n".join(
            [
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  texure-server-v0.1.0-aarch64-unknown-linux-gnu.tar.gz",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  texure-server-v0.1.0-x86_64-pc-windows-msvc.zip",
                "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  texure-server-v0.1.0-x86_64-unknown-linux-gnu.tar.gz",
            ]
        )
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sums_path = root / "SHA256SUMS.txt"
            out_path = root / "nested" / "release-body.md"
            sums_path.write_text(sample_sums + "\n", encoding="utf-8")

            rc = release_contract_main(
                [
                    "--render-body",
                    "--version",
                    "v0.1.0",
                    "--checksums-file",
                    str(sums_path),
                    "--output",
                    str(out_path),
                ]
            )
            self.assertEqual(rc, 0)
            rendered = out_path.read_text(encoding="utf-8")
            self.assertIn("## texure-server v0.1.0", rendered)
            self.assertIn("texure-server-v0.1.0-aarch64-unknown-linux-gnu.tar.gz", rendered)
            self.assertIn("texure-server-v0.1.0-x86_64-pc-windows-msvc.zip", rendered)
            self.assertIn("texure-server-v0.1.0-x86_64-unknown-linux-gnu.tar.gz", rendered)
            self.assertNotIn("{{", rendered)

            with contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    release_contract_main(["--render-body", "--version", "v0.1.0"])

    def test_synthetic_compliant_repo_passes_and_regressions_fail(self) -> None:
        manifest = load_manifest()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / ".github" / "workflows").mkdir(parents=True)
            (root / "crates" / "texure-server").mkdir(parents=True)
            (root / "docs").mkdir(parents=True)

            (root / ".github" / "workflows" / "ci.yml").write_text(
                SAMPLE_COMPLIANT_CI_YML, encoding="utf-8"
            )
            (root / "Cargo.toml").write_text(
                '[workspace.package]\nversion = "0.1.0"\n', encoding="utf-8"
            )
            (root / "crates" / "texure-server" / "Cargo.toml").write_text(
                '[package]\nname = "texure-server"\n[dependencies]\ntexure-contract = { path = "../texure-contract", version = "0.1.0" }\n',
                encoding="utf-8",
            )
            (root / "docs" / "release-runbook.md").write_text(
                SAMPLE_COMPLIANT_RUNBOOK, encoding="utf-8"
            )
            (root / "docs" / "repo-map.md").write_text(
                "# Repo map\n- docs/release-runbook.md\n", encoding="utf-8"
            )

            report = evaluate_release_contract(root, manifest)
            self.assertTrue(report.passed, msg=f"Unexpected errors: {report.checks}")

            # 1. Reversed cargo publish order alone
            reversed_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "cargo publish -p texure-contract --locked\n          cargo publish -p texure-server --locked",
                "cargo publish -p texure-server --locked\n          cargo publish -p texure-contract --locked",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(reversed_ci, encoding="utf-8")
            rev_report = evaluate_release_contract(root, manifest)
            self.assertTrue(
                any("order invalid" in msg for msg in rev_report.checks["cargo_publish_and_pin"])
            )

            # 2. Missing version pin alone
            (root / ".github" / "workflows" / "ci.yml").write_text(
                SAMPLE_COMPLIANT_CI_YML, encoding="utf-8"
            )
            (root / "crates" / "texure-server" / "Cargo.toml").write_text(
                '[package]\nname = "texure-server"\n[dependencies]\ntexure-contract = { path = "../texure-contract" }\n',
                encoding="utf-8",
            )
            pin_report = evaluate_release_contract(root, manifest)
            self.assertTrue(
                any("pin `version` alongside `path`" in msg for msg in pin_report.checks["cargo_publish_and_pin"])
            )

            # 3. Missing path alone (registry-only dep)
            (root / "crates" / "texure-server" / "Cargo.toml").write_text(
                '[package]\nname = "texure-server"\n[dependencies]\ntexure-contract = { version = "0.1.0" }\n',
                encoding="utf-8",
            )
            path_report = evaluate_release_contract(root, manifest)
            self.assertTrue(
                any("pin `version` alongside `path`" in msg for msg in path_report.checks["cargo_publish_and_pin"])
            )

            # Restore valid Cargo.toml
            (root / "crates" / "texure-server" / "Cargo.toml").write_text(
                '[package]\nname = "texure-server"\n[dependencies]\ntexure-contract = { path = "../texure-contract", version = "0.1.0" }\n',
                encoding="utf-8",
            )

            # 4. Separate-step cargo publish ordering passes
            multi_step_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "        run: |\n          cargo publish -p texure-contract --locked\n          cargo publish -p texure-server --locked",
                "        run: cargo publish -p texure-contract --locked\n      - name: Publish server\n        env:\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}\n        run: cargo publish -p texure-server --locked",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(multi_step_ci, encoding="utf-8")
            self.assertTrue(evaluate_release_contract(root, manifest).passed)

            # 5. Missing .zip upload fails
            no_zip_ci = multi_step_ci.replace("texure-server-*.zip ", "")
            (root / ".github" / "workflows" / "ci.yml").write_text(no_zip_ci, encoding="utf-8")
            self.assertTrue(evaluate_release_contract(root, manifest).checks["upload_step"])

            # 6. Missing SHA256SUMS.txt in gh release args (even when earlier command mentions it)
            no_sums_upload_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "texure-server-*.tar.gz texure-server-*.zip SHA256SUMS.txt \\",
                "texure-server-*.tar.gz texure-server-*.zip \\",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(no_sums_upload_ci, encoding="utf-8")
            self.assertTrue(
                any("SHA256SUMS.txt" in msg for msg in evaluate_release_contract(root, manifest).checks["upload_step"])
            )

            # 7. Publish before gh release create fails
            early_publish_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "      - name: Render release body & create GitHub Release",
                "      - name: Publish crates early\n        env:\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}\n        run: |\n          cargo publish -p texure-contract --locked\n          cargo publish -p texure-server --locked\n      - name: Render release body & create GitHub Release",
            ).replace(
                "      - name: Publish crates to crates.io\n        env:\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}\n        run: |\n          cargo publish -p texure-contract --locked\n          cargo publish -p texure-server --locked\n",
                "",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(early_publish_ci, encoding="utf-8")
            self.assertTrue(
                any("after `gh release create`" in msg for msg in evaluate_release_contract(root, manifest).checks["cargo_publish_and_pin"])
            )

            # 8. Token on wrong step (release step instead of publish step) fails
            wrong_token_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}",
                "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}",
            ).replace(
                "      - name: Publish crates to crates.io\n        env:\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}",
                "      - name: Publish crates to crates.io",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(wrong_token_ci, encoding="utf-8")
            self.assertTrue(
                any("effective `CARGO_REGISTRY_TOKEN`" in msg for msg in evaluate_release_contract(root, manifest).checks["cargo_publish_and_pin"])
            )

            # 9. Sibling jobs without `needs` dependency fail publish-order check
            sibling_jobs_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "      - name: Publish crates to crates.io",
                "  publish-crates:\n    needs: [release]\n    runs-on: ubuntu-latest\n    steps:\n      - name: Publish crates to crates.io",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(sibling_jobs_ci, encoding="utf-8")
            self.assertTrue(
                any("after `gh release create`" in msg for msg in evaluate_release_contract(root, manifest).checks["cargo_publish_and_pin"])
            )

            # 10. Negated `if`, narrow tag filter, echo checksum, missing --target, literal `version`, and missing repo-map entry
            bad_targets_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "tags: ['v*']", "tags: ['v0.1.0']"
            ).replace(
                "if: startsWith(github.ref, 'refs/tags/v')",
                "if: ${{ !startsWith(github.ref, 'refs/tags/v') }}",
            ).replace(
                "cargo build --release --locked --target ${{ matrix.target }} -p texure-server",
                "cargo build --release --locked -p texure-server",
            ).replace(
                "texure-server-${{ github.ref_name }}-x86_64-unknown-linux-gnu.tar.gz",
                "texure-server-version-x86_64-unknown-linux-gnu.tar.gz",
            ).replace(
                "sha256sum texure-server-*.tar.gz texure-server-*.zip > SHA256SUMS.txt",
                'echo "sha256sum > SHA256SUMS.txt"',
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(bad_targets_ci, encoding="utf-8")
            (root / "docs" / "repo-map.md").write_text("# Repo map\n", encoding="utf-8")
            multi_fail = evaluate_release_contract(root, manifest)
            self.assertTrue(multi_fail.checks["targets"])
            self.assertTrue(multi_fail.checks["build_and_archives"])
            self.assertTrue(multi_fail.checks["checksum_step"])
            self.assertTrue(multi_fail.checks["runbook_and_reference"])


class TestLiveRepoReleaseContract(unittest.TestCase):
    """Live repository release contract assertions."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.manifest = load_manifest()
        cls.report = evaluate_release_contract(DEFAULT_REPO_ROOT, cls.manifest)
        ci_text = (DEFAULT_REPO_ROOT / cls.manifest["ci_workflow"]).read_text(encoding="utf-8")
        cls.ci_text = ci_text
        cls.workflow = parse_yaml_subset(ci_text)

    def test_live_release_targets(self) -> None:
        errs = check_release_targets(self.workflow, self.manifest)
        self.assertFalse(errs, msg="\n".join(errs))

    def test_live_build_and_archive_names(self) -> None:
        errs = check_build_and_archives(self.workflow, self.manifest)
        self.assertFalse(errs, msg="\n".join(errs))

    def test_live_checksum_step(self) -> None:
        errs = check_checksum_step(self.workflow, self.manifest)
        self.assertFalse(errs, msg="\n".join(errs))

    def test_live_upload_step(self) -> None:
        errs = check_upload_step(self.workflow, self.manifest)
        self.assertFalse(errs, msg="\n".join(errs))

    def test_live_cargo_publish_and_cargo_toml_pin(self) -> None:
        errs = self.report.checks["cargo_publish_and_pin"]
        self.assertFalse(errs, msg="\n".join(errs))

    def test_live_runbook_and_reference(self) -> None:
        errs = check_runbook_and_reference(DEFAULT_REPO_ROOT, self.ci_text, self.manifest)
        self.assertFalse(errs, msg="\n".join(errs))


if __name__ == "__main__":
    unittest.main()
