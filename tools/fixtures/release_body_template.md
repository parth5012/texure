<!-- texure-release-body:start -->
## texure-server {{VERSION}}

Prebuilt MCP stdio server binaries for Linux (`x86_64`, `aarch64`) and Windows (`x86_64`).

### Downloads

- `texure-server-{{VERSION}}-x86_64-unknown-linux-gnu.tar.gz` (Linux x86_64)
- `texure-server-{{VERSION}}-aarch64-unknown-linux-gnu.tar.gz` (Linux ARM64)
- `texure-server-{{VERSION}}-x86_64-pc-windows-msvc.zip` (Windows x86_64)

Or install from crates.io:

```sh
cargo install texure-server --version {{CRATE_VERSION}} --locked
```

### Verify Checksums

Linux (download your target `.tar.gz` and `SHA256SUMS.txt`, and confirm the line reports `OK`):

```sh
sha256sum --ignore-missing -c SHA256SUMS.txt
```

Windows (PowerShell — compare the printed `Hash` case-insensitively against the `texure-server-{{VERSION}}-x86_64-pc-windows-msvc.zip` entry in `SHA256SUMS.txt`, and stop if the hashes differ):

```powershell
Get-FileHash .\texure-server-{{VERSION}}-x86_64-pc-windows-msvc.zip -Algorithm SHA256
```

### SHA256SUMS.txt

```text
{{SHA256SUMS}}
```

See [docs/release-runbook.md](https://github.com/parth5012/texure/blob/{{VERSION}}/docs/release-runbook.md) for the release and verification playbook.
<!-- texure-release-body:end -->
