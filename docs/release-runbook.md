# Texure Release Runbook

Release procedure for `texure` (`texure-contract`, `texure-server`, and v1 `mavenLocal` Android distribution), aligned with `DECISIONS.md` (#164) and `docs/lld-ci.md`.

## 1. Overview & Release Matrix

Tagged releases (`vX.Y.Z`) build and publish the Rust MCP stdio server (`texure-server`) prebuilt binaries and the Rust crates (`texure-contract` and `texure-server`) on crates.io.

### Target Matrix (v1)

| Target Triple | Runner | Binary | Release Archive |
|---|---|---|---|
| `x86_64-unknown-linux-gnu` | `ubuntu-22.04` (glibc >= 2.35) | `texure-server` | `texure-server-<tag>-x86_64-unknown-linux-gnu.tar.gz` |
| `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm` (glibc >= 2.39) | `texure-server` | `texure-server-<tag>-aarch64-unknown-linux-gnu.tar.gz` |
| `x86_64-pc-windows-msvc` | `windows-latest` | `texure-server.exe` | `texure-server-<tag>-x86_64-pc-windows-msvc.zip` |

### Release Assets & Scope Notes

- **Checksums**: A single combined `SHA256SUMS.txt` (`<sha256>  <filename>`) covering all 3 archives is uploaded to the GitHub Release and embedded in the release body.
- **Release Notes**: Rendered from `tools/fixtures/release_body_template.md` (via `python3 tools/release_contract.py --render-body`) combined with GitHub's `--generate-notes`. No standalone `CHANGELOG.md` is maintained.
- **Out of scope in v1**:
  - `aarch64-apple-darwin` (macOS dropped from the v1 release matrix).
  - `companion` (Tauri desktop/Android app is not part of this tag pipeline).
  - Maven Central / Gradle Plugin Portal publishing (`android/bridge` and `android/gradle-plugin` are distributed via `mavenLocal` in v1).

## 2. Versioning & Contract Freeze Policy

- **SemVer**: Releases use `vX.Y.Z` Git tags matching workspace crate version `X.Y.Z`.
- **Breaking changes**: Any breaking change to the MCP tool schemas, bridge HTTP routes, or `schema_version` (`1`) requires:
  1. Updating `docs/bridge-contract.md` and `docs/behavior-spec.md` before code.
  2. Recording a `DECISIONS.md` entry.
  3. Bumping the major version (`X+1.0.0`).
- **Frozen tool surface**: The 6 MCP tools (`device_tree`, `tap`, `type`, `keypress`, `screenshot`, `wait_for`) remain frozen per `docs/guardrails.md` (G7) unless explicitly changed with a `DECISIONS.md` entry.
- **Version locations kept in sync**:
  - `Cargo.toml` (`[workspace.package].version`)
  - `crates/texure-server/Cargo.toml` (`texure-contract = { path = "../texure-contract", version = "X.Y.Z" }`)
  - `android/bridge/build.gradle.kts` (`version = "X.Y.Z"`)
  - `android/gradle-plugin/build.gradle.kts` (`version = "X.Y.Z"`)
  - `android/gradle-plugin/src/main/kotlin/com/texure/gradle/TexureBridgePlugin.kt` (`BRIDGE_VERSION = "X.Y.Z"`)

## 3. Pre-flight Checklist

Run and verify all gates on a clean checkout of `main` before tagging:

1. **Rust & lint gates**:
   ```sh
   cargo fmt --all -- --check
   cargo clippy -p texure-contract -p texure-lint -p texure-server -p texure-blackbox -p companion --all-targets -- -D warnings
   cargo run -p texure-lint
   cargo test --workspace
   cargo run -p texure-blackbox -- --target mcp-fake
   ```
2. **Release contract & packaging checks (requires Python >= 3.11 for stdlib `tomllib`)**:
   ```sh
   python3 tools/release_contract.py
   python3 tools/release_contract.py --verify-tag vX.Y.Z
   python3 -m unittest discover -s tools -p "test_*.py" -v
   cargo publish --dry-run -p texure-contract
   cargo package --list --allow-dirty -p texure-server
   ```
   *(Note: full `cargo package -p texure-server` verification against crates.io only succeeds after `texure-contract` of that version is published; `--list` verifies `Cargo.lock` and `assets/inspect.html` inclusion pre-publish.)*
3. **Android build & release-leak probe**:
   ```sh
   cd android && ./gradlew :gradle-plugin:publishToMavenLocal :bridge:publishToMavenLocal assembleDebug assembleRelease --no-daemon
   ```
4. **Credentials & crates.io ownership**:
   - Confirm the repository secret `CARGO_REGISTRY_TOKEN` is configured in GitHub Actions with publish permissions.
   - Before the first publish of a crate name, confirm `texure-contract` and `texure-server` are owned/available on crates.io (`docs/lld-ci.md` `CARGO-CRATE-NAME`).

## 4. Cut a Release

1. If cutting a new version `X.Y.Z`, update the synced version locations listed in Section 2, verify `python3 tools/release_contract.py` and the Section 3 checks pass, and merge the version-bump PR to `main`.
2. After the version-bump PR is merged, fetch and fast-forward local `main`, and verify its workspace version matches `X.Y.Z`:
   ```sh
   git checkout main
   git pull --ff-only origin main
   python3 -c 'import tomllib; v = tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"]; assert v == "X.Y.Z", v'
   python3 tools/release_contract.py
   ```
3. Create an annotated tag on that fast-forwarded `main` commit and push it to GitHub:
   ```sh
   git tag -a vX.Y.Z -m "Release vX.Y.Z"
   git push origin vX.Y.Z
   ```

## 5. Automated CI Pipeline

Pushing `refs/tags/v*` triggers `.github/workflows/ci.yml` (tag workflows have `cancel-in-progress: false` so an in-flight publish is never aborted mid-release):

1. **`lint` → `rust-test` & `android-build`**: Standard PR/push quality gates run first across Linux and Windows, including `tools/release_contract.py` and `tools/test_release_contract.py`.
2. **`release`** (`if: startsWith(github.ref, 'refs/tags/v')`, `needs: [rust-test, android-build]`):
   - Builds `cargo build --release --target <target> -p texure-server` for the 3 matrix targets (`--locked` is omitted because `Cargo.lock` is gitignored).
   - Strips Linux binaries (`strip`), packages `.tar.gz` (Linux) and `.zip` (Windows) as `texure-server-<tag>-<target>.<ext>`, and uploads per-target artifacts via `actions/upload-artifact@v4` (`overwrite: true`).
3. **`release-publish`** (`needs: [release]`, `permissions: contents: write`):
   - Sets up Python 3.12 and verifies `python3 tools/release_contract.py --verify-tag "$GITHUB_REF_NAME"` (ensuring `^vX.Y.Z` tag format matches `Cargo.toml` and `crates/texure-server/Cargo.toml` before touching GitHub Releases or crates.io).
   - Downloads all 3 archives into `dist/` via `actions/download-artifact@v4` (`merge-multiple: true`).
   - Generates deterministic `SHA256SUMS.txt` (`LC_ALL=C` sorted `sha256sum` across the 3 archives).
   - Renders `tools/fixtures/release_body_template.md` via `python3 tools/release_contract.py --render-body --version "$GITHUB_REF_NAME" --checksums-file dist/SHA256SUMS.txt --output dist/release-body.md`.
   - Creates the GitHub Release and uploads the 3 archives + `SHA256SUMS.txt` via `gh release create "$GITHUB_REF_NAME" ... --generate-notes --notes-file dist/release-body.md` (`GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}`); on retry, skips replacement if the published release already holds all 4 assets, or repairs incomplete/draft releases under `--draft=true` before re-publishing with managed notes preserved outside rollback notices.
   - Verifies `CARGO_REGISTRY_TOKEN` is non-empty and publishes crates in dependency order: skips any crate version already present on crates.io, retries `cargo publish -p texure-contract` on transient errors, then publishes `texure-server` with backoff retries for crates.io index propagation.

## 6. Post-Release Verification & Android `mavenLocal` Note

1. **Verify GitHub Release assets**:
   Download your platform archive (or all 3 archives) and `SHA256SUMS.txt` from the GitHub Release page and verify checksums:
   ```sh
   sha256sum --ignore-missing -c SHA256SUMS.txt
   ```
   (Confirm the output prints `<your-archive>: OK`; omit `--ignore-missing` when verifying all 3 archives together.)
   On Windows PowerShell:
   ```powershell
   Get-FileHash .\texure-server-vX.Y.Z-x86_64-pc-windows-msvc.zip -Algorithm SHA256
   ```
   (Compare the printed `Hash` case-insensitively against the `texure-server-vX.Y.Z-x86_64-pc-windows-msvc.zip` entry in `SHA256SUMS.txt`, and stop if the hashes differ.)
2. **Smoke-test the binary**:
   Extract the archive for your host and run `./texure-server --help` (or send an MCP `initialize` request over stdio).
3. **Verify crates.io install**:
   ```sh
   cargo install texure-server --version X.Y.Z --locked
   ```
4. **Android `mavenLocal` note (v1)**:
   Android artifacts (`com.texure:bridge` and Gradle plugin `com.texure.bridge`) are not published to Maven Central or Gradle Plugin Portal in v1. Target-app developers install them locally from the tagged checkout:
   ```sh
   git checkout vX.Y.Z
   cd android && ./gradlew :gradle-plugin:publishToMavenLocal :bridge:publishToMavenLocal --no-daemon
   ```

## 7. Rollback & `cargo yank` Recovery

Crates.io publishes are immutable and cannot be overwritten or deleted.

1. **Yank broken crates.io versions** (prevents new builds from resolving the broken version):
   ```sh
   cargo yank --version X.Y.Z texure-server
   cargo yank --version X.Y.Z texure-contract
   ```
   (Only yank `texure-contract` if `texure-contract` itself is defective; otherwise yank `texure-server` only.)
2. **Mitigate the GitHub Release**:
   - Never delete or force-move a published `vX.Y.Z` tag once crates or binaries have been fetched externally.
   - Mark the release as pre-release and prepend a warning notice without overwriting checksums or generated notes:
     ```sh
     body="$(gh release view vX.Y.Z --json body -q .body)" && [ -n "$body" ] &&
       printf '%s\n\n%s\n' '> **WARNING:** yanked due to <reason>. Upgrade to vX.Y.(Z+1).' "$body" > /tmp/release-warning.md &&
       gh release edit vX.Y.Z --prerelease --notes-file /tmp/release-warning.md
     ```
3. **Fix forward**:
   Land the fix on `main`, bump to `vX.Y.(Z+1)` following Sections 3–4, and publish the patch release.
