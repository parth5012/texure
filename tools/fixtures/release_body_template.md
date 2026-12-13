## texure-server {{VERSION}}

Prebuilt MCP stdio server binaries for Linux (`x86_64`, `aarch64`) and Windows (`x86_64`).

### Downloads

- `texure-server-{{VERSION}}-x86_64-unknown-linux-gnu.tar.gz` (Linux x86_64)
- `texure-server-{{VERSION}}-aarch64-unknown-linux-gnu.tar.gz` (Linux ARM64)
- `texure-server-{{VERSION}}-x86_64-pc-windows-msvc.zip` (Windows x86_64)

Or install from crates.io:

```sh
cargo install texure-server --locked
```

### Verify Checksums

Linux:

```sh
sha256sum -c SHA256SUMS.txt
```

Windows (PowerShell):

```powershell
Get-FileHash .\texure-server-{{VERSION}}-x86_64-pc-windows-msvc.zip -Algorithm SHA256
```

### SHA256SUMS.txt

```text
{{SHA256SUMS}}
```

See [docs/release-runbook.md](docs/release-runbook.md) for the release and verification playbook.
