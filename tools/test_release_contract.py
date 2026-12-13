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
import tomllib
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
    merge_release_body,
    parse_yaml_subset,
    render_release_body,
    verify_release_tag,
)


SAMPLE_COMPLIANT_CI_YML = """\
name: CI
on:
  push:
    branches: [main]
    tags: ['v*']
concurrency:
  group: ${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: ${{ !startsWith(github.ref, 'refs/tags/v') }}
jobs:
  lint:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Release Contract Check (#165)
        run: |
          python3 tools/release_contract.py
          python3 -m unittest discover -s tools -p "test_*.py"
  rust-test:
    needs: [lint]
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
          - os: ubuntu-22.04
            target: x86_64-unknown-linux-gnu
            binary_name: texure-server
            asset_name: texure-server-${{ github.ref_name }}-x86_64-unknown-linux-gnu.tar.gz
          - os: ubuntu-24.04-arm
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
        run: cargo build --release --target ${{ matrix.target }} -p texure-server
      - name: Package Linux archive (.tar.gz)
        if: endsWith(matrix.asset_name, '.tar.gz')
        run: tar -C stage -czf "dist/${{ matrix.asset_name }}" "${{ matrix.binary_name }}"
      - name: Package Windows archive (.zip)
        if: endsWith(matrix.asset_name, '.zip')
        run: Compress-Archive -Path "stage/${{ matrix.binary_name }}" -DestinationPath "dist/${{ matrix.asset_name }}" -Force
      - name: Upload release archive
        uses: actions/upload-artifact@v4
        with:
          name: release-${{ matrix.target }}
          path: dist/${{ matrix.asset_name }}
          overwrite: true
  release-publish:
    name: Publish Release & Crates (docs/release-runbook.md)
    if: startsWith(github.ref, 'refs/tags/v')
    needs: [release]
    runs-on: ubuntu-latest
    permissions:
      contents: write
    steps:
      - uses: actions/checkout@v4
      - name: Verify tag matches workspace crate versions
        run: python3 tools/release_contract.py --verify-tag "${{ github.ref_name }}"
      - name: Download release archives
        uses: actions/download-artifact@v4
        with:
          pattern: release-*
          path: dist
          merge-multiple: true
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
          cargo publish -p texure-contract
          cargo publish -p texure-server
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

    def test_rejects_trailing_unconsumed_yaml(self) -> None:
        with self.assertRaises(YamlParseError):
            parse_yaml_subset("jobs:\n  release: {}\n bad_indent: 1\n")
        with self.assertRaises(YamlParseError):
            parse_yaml_subset("a: 1\n  nested_under_scalar: 2\n")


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
            render_release_body(template_text, "0.1.0", sample_sums)
        with self.assertRaises(ValueError):
            render_release_body(template_text, "version1", sample_sums)
        with self.assertRaises(ValueError):
            render_release_body(template_text, "v01.02.03", sample_sums)
        with self.assertRaises(ValueError):
            render_release_body(template_text, "v1.2.3-01", sample_sums)
        with self.assertRaises(ValueError):
            render_release_body(template_text, "v1.2.3-alpha..1", sample_sums)
        with self.assertRaises(ValueError):
            render_release_body(template_text, sample_version, "   ")
        with self.assertRaises(ValueError):
            render_release_body(template_text, sample_version, "not-a-sha256  file.tar.gz")
        with self.assertRaises(ValueError):
            render_release_body("## {{VERSION}} {{CRATE_VERSION}}", sample_version, sample_sums)
        with self.assertRaises(ValueError):
            render_release_body(
                template_text + "\n{{FOO BAR}}\n", sample_version, sample_sums
            )

    def test_verify_release_tag_matches_and_rejects_mismatch(self) -> None:
        ws_data = tomllib.loads((DEFAULT_REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        ws_ver = str(ws_data["workspace"]["package"]["version"])
        expected_tag = f"v{ws_ver}"
        mismatch_tag = "v99.99.99" if ws_ver != "99.99.99" else "v0.0.1"

        self.assertEqual(verify_release_tag(expected_tag, DEFAULT_REPO_ROOT), [])
        self.assertTrue(verify_release_tag(mismatch_tag, DEFAULT_REPO_ROOT))
        self.assertTrue(verify_release_tag(ws_ver, DEFAULT_REPO_ROOT))
        self.assertEqual(release_contract_main(["--verify-tag", expected_tag]), 0)
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(release_contract_main(["--verify-tag", mismatch_tag]), 1)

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
            (root / "tools" / "fixtures").mkdir(parents=True)
            (root / "tools" / "fixtures" / "release_body_template.md").write_text(
                DEFAULT_TEMPLATE_PATH.read_text(encoding="utf-8"), encoding="utf-8"
            )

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
                "cargo publish -p texure-contract\n          cargo publish -p texure-server",
                "cargo publish -p texure-server\n          cargo publish -p texure-contract",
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
                "        run: |\n          cargo publish -p texure-contract\n          cargo publish -p texure-server",
                "        run: cargo publish -p texure-contract\n      - name: Publish server\n        env:\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}\n        run: cargo publish -p texure-server",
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
                "      - name: Publish crates early\n        env:\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}\n        run: |\n          cargo publish -p texure-contract\n          cargo publish -p texure-server\n      - name: Render release body & create GitHub Release",
            ).replace(
                "      - name: Publish crates to crates.io\n        env:\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}\n        run: |\n          cargo publish -p texure-contract\n          cargo publish -p texure-server\n",
                "",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(early_publish_ci, encoding="utf-8")
            self.assertTrue(
                any("after `gh release create`" in msg for msg in evaluate_release_contract(root, manifest).checks["cargo_publish_and_pin"])
            )

            # 8. Token on wrong step or inline empty `CARGO_REGISTRY_TOKEN=` fails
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
            spoof_token_ci = wrong_token_ci.replace(
                "cargo publish -p texure-contract",
                "CARGO_REGISTRY_TOKEN= cargo publish -p texure-contract",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(spoof_token_ci, encoding="utf-8")
            self.assertTrue(
                any("effective `CARGO_REGISTRY_TOKEN`" in msg for msg in evaluate_release_contract(root, manifest).checks["cargo_publish_and_pin"])
            )

            # 9. Sibling jobs without `needs` dependency fail publish-order check
            sibling_jobs_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "      - name: Publish crates to crates.io",
                "  publish-crates:\n    if: startsWith(github.ref, 'refs/tags/v')\n    needs: [release]\n    runs-on: ubuntu-latest\n    steps:\n      - name: Publish crates to crates.io",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(sibling_jobs_ci, encoding="utf-8")
            self.assertTrue(
                any("after `gh release create`" in msg for msg in evaluate_release_contract(root, manifest).checks["cargo_publish_and_pin"])
            )

            # 10. Negated `if` on release-publish, inverted concurrency (no `!`), wrong runner, job permissions override, commented --verify-tag, empty step env override
            neg_pub_if = SAMPLE_COMPLIANT_CI_YML.replace(
                "  release-publish:\n    name: Publish Release & Crates (docs/release-runbook.md)\n    if: startsWith(github.ref, 'refs/tags/v')",
                "  release-publish:\n    name: Publish Release & Crates (docs/release-runbook.md)\n    if: ${{ !startsWith(github.ref, 'refs/tags/v') }}",
            ).replace(
                "cancel-in-progress: ${{ !startsWith(github.ref, 'refs/tags/v') }}",
                "cancel-in-progress: ${{ startsWith(github.ref, 'refs/tags/v') }}",
            ).replace(
                "os: ubuntu-24.04-arm",
                "os: ubuntu-latest",
            ).replace(
                "name: CI\n",
                "name: CI\npermissions:\n  contents: write\n",
            ).replace(
                "    permissions:\n      contents: write\n",
                "    permissions:\n      contents: read\n",
            ).replace(
                "      - name: Verify tag matches workspace crate versions\n        run: python3 tools/release_contract.py --verify-tag \"${{ github.ref_name }}\"\n",
                "      - name: Verify tag matches workspace crate versions\n        run: \"# --verify-tag\"\n",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(neg_pub_if, encoding="utf-8")
            neg_report = evaluate_release_contract(root, manifest)
            self.assertTrue(any("jobs.release-publish.if" in m for m in neg_report.checks["targets"]))
            self.assertTrue(any("cancel-in-progress" in m for m in neg_report.checks["targets"]))
            self.assertTrue(any("ubuntu-24.04-arm" in m for m in neg_report.checks["targets"]))
            self.assertTrue(any("permissions: contents: write" in m for m in neg_report.checks["cargo_publish_and_pin"]))
            self.assertTrue(any("--verify-tag" in m for m in neg_report.checks["cargo_publish_and_pin"]))

            # Missing concurrency entirely & empty step-level env override over job-level env
            no_conc_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "concurrency:\n  group: ${{ github.workflow }}-${{ github.ref }}\n  cancel-in-progress: ${{ !startsWith(github.ref, 'refs/tags/v') }}\n",
                "",
            ).replace(
                "  release-publish:\n",
                "  release-publish:\n    env:\n      CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}\n",
            ).replace(
                "      - name: Publish crates to crates.io\n        env:\n          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}",
                "      - name: Publish crates to crates.io\n        env:\n          CARGO_REGISTRY_TOKEN: \"\"",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(no_conc_ci, encoding="utf-8")
            no_conc_report = evaluate_release_contract(root, manifest)
            self.assertTrue(any("concurrency" in m for m in no_conc_report.checks["targets"]))
            self.assertTrue(any("effective `CARGO_REGISTRY_TOKEN`" in m for m in no_conc_report.checks["cargo_publish_and_pin"]))

            # 11. Tar-only checksum even with stray `echo .zip`, missing lint ratchet, missing packaging/upload-artifact
            tar_only_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "sha256sum texure-server-*.tar.gz texure-server-*.zip > SHA256SUMS.txt",
                "echo texure-server-*.zip\n          sha256sum texure-server-*.tar.gz > SHA256SUMS.txt",
            ).replace(
                "          python3 tools/release_contract.py\n          python3 -m unittest discover -s tools -p \"test_*.py\"",
                "          echo skipped",
            ).replace(
                "run: Compress-Archive -Path \"stage/${{ matrix.binary_name }}\" -DestinationPath \"dist/${{ matrix.asset_name }}\" -Force",
                "run: echo nozip",
            ).replace(
                "overwrite: true",
                "overwrite: false",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(tar_only_ci, encoding="utf-8")
            tar_report = evaluate_release_contract(root, manifest)
            self.assertTrue(tar_report.checks["checksum_step"])
            self.assertTrue(any("Compress-Archive" in m for m in tar_report.checks["build_and_archives"]))
            self.assertTrue(any("upload-artifact" in m for m in tar_report.checks["build_and_archives"]))
            self.assertTrue(any("jobs.lint" in m for m in tar_report.checks["build_and_archives"]))

            # 12. Narrow tag filter, negated release `if`, echo checksum, missing --target, and missing repo-map entry
            bad_targets_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "tags: ['v*']", "tags: ['v0.1.0']"
            ).replace(
                "  release:\n    name: Release Assets\n    if: startsWith(github.ref, 'refs/tags/v')",
                "  release:\n    name: Release Assets\n    if: ${{ !startsWith(github.ref, 'refs/tags/v') }}",
            ).replace(
                "cargo build --release --target ${{ matrix.target }} -p texure-server",
                "cargo build --release -p texure-server",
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

            # 13. Literal archive name isolated (keeping --target) still fails archive-name check
            bad_archive_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "texure-server-${{ github.ref_name }}-x86_64-unknown-linux-gnu.tar.gz",
                "texure-server-version-x86_64-unknown-linux-gnu.tar.gz",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(bad_archive_ci, encoding="utf-8")
            bad_archive_errs = check_build_and_archives(parse_yaml_subset(bad_archive_ci), manifest)
            self.assertTrue(any("archive name" in m for m in bad_archive_errs))

            # 14. Boolean `cancel-in-progress: false` is accepted alongside `!startsWith(...)`
            bool_false_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "cancel-in-progress: ${{ !startsWith(github.ref, 'refs/tags/v') }}",
                "cancel-in-progress: false",
            )
            self.assertEqual(check_release_targets(parse_yaml_subset(bool_false_ci), manifest), [])

            # 15. Filtered/overwritten `archives` array after mapfile fails checksum check independently
            filtered_array_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "sha256sum texure-server-*.tar.gz texure-server-*.zip > SHA256SUMS.txt",
                (
                    "mapfile -t archives < <(printf '%s\\n' texure-server-*.tar.gz texure-server-*.zip)\n"
                    "          archives=(texure-server-*.tar.gz)\n"
                    '          sha256sum "${archives[@]}" > SHA256SUMS.txt'
                ),
            )
            filtered_errs = check_checksum_step(parse_yaml_subset(filtered_array_ci), manifest)
            self.assertTrue(filtered_errs)

            # 16. Each gh release path (`create` vs `upload`) must independently carry SHA256SUMS.txt
            split_release_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                '          gh release create "${{ github.ref_name }}" \\\n'
                '            texure-server-*.tar.gz texure-server-*.zip SHA256SUMS.txt \\\n'
                "            --generate-notes --notes-file release-body.md",
                (
                    '          gh release upload "${{ github.ref_name }}" \\\n'
                    "            texure-server-*.tar.gz texure-server-*.zip SHA256SUMS.txt --clobber\n"
                    '          gh release create "${{ github.ref_name }}" \\\n'
                    "            texure-server-*.tar.gz texure-server-*.zip \\\n"
                    "            --generate-notes --notes-file release-body.md"
                ),
            )
            split_errs = check_upload_step(parse_yaml_subset(split_release_ci), manifest)
            self.assertTrue(any("gh release create" in m and "SHA256SUMS.txt" in m for m in split_errs))

            # 17. Conditional `if: false` on `--verify-tag` step is rejected and cannot satisfy ordering
            skipped_verify_ci = SAMPLE_COMPLIANT_CI_YML.replace(
                "      - name: Verify tag matches workspace crate versions\n",
                "      - name: Verify tag matches workspace crate versions\n        if: false\n",
            )
            (root / ".github" / "workflows" / "ci.yml").write_text(skipped_verify_ci, encoding="utf-8")
            skipped_report = evaluate_release_contract(root, manifest)
            self.assertTrue(any("--verify-tag" in m for m in skipped_report.checks["cargo_publish_and_pin"]))

    def test_merge_release_body_preserves_rollback_warning_and_notes(self) -> None:
        manifest = load_manifest()
        sums = (
            "a" * 64 + "  texure-server-v0.1.0-aarch64-unknown-linux-gnu.tar.gz\n"
            + "b" * 64 + "  texure-server-v0.1.0-x86_64-pc-windows-msvc.zip\n"
            + "c" * 64 + "  texure-server-v0.1.0-x86_64-unknown-linux-gnu.tar.gz\n"
        )
        new_body = render_release_body(DEFAULT_TEMPLATE_PATH.read_text(encoding="utf-8"), "v0.1.0", sums)
        existing = (
            "> **WARNING:** yanked due to crash. Upgrade to v0.1.1.\n\n"
            "<!-- texure-release-body:start -->\nstale managed text\n<!-- texure-release-body:end -->\n\n"
            "## What's Changed\n* Fix pipeline\n"
        )
        merged = merge_release_body(existing, new_body)
        self.assertIn("> **WARNING:** yanked due to crash. Upgrade to v0.1.1.", merged)
        self.assertIn("## What's Changed\n* Fix pipeline", merged)
        self.assertIn("a" * 64, merged)
        self.assertNotIn("stale managed text", merged)
        self.assertIn("Get-FileHash", merged)
        self.assertIn("stop if the hashes differ", merged)
        self.assertFalse(check_upload_step(parse_yaml_subset(SAMPLE_COMPLIANT_CI_YML), manifest))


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
