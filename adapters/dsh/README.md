# Dolores DSH compatibility

HC00 is an isolated feasibility suite. It does not activate plugins in Dolores or
modify a user profile. The [protocol](../../docs/design/harness-compatibility-protocol.md)
separates tested probe behavior from production work in HC01–HC08.

Use Node **24.22.1**, npm, Rust MSVC and Python on Windows. From the repository root:

```powershell
npm ci --ignore-scripts --no-audit --no-fund --prefix adapters/dsh
cargo build --locked --manifest-path adapters/dsh/probes/native/Cargo.toml
node --experimental-transform-types --test adapters/dsh/probes/*.test.mjs
cargo clippy --locked --manifest-path adapters/dsh/probes/native/Cargo.toml -- -D warnings
```

`HC00_NATIVE` can select another build of the fixture. Tests retain synthetic
journals under ignored `output/hc00/`. They call no model or IM provider. The
fixture is an isolated Cargo workspace; production build behavior is unchanged.
Fault injection is restricted to this executable.

For the real Windows lifecycle/bundle probe, use the official Node executable and
full Node LICENSE named in the baseline/probe. It verifies both digests, copies
into a fresh output directory, retains notices, and stops only owned processes:

```powershell
python scripts/probe-harness-compatibility-windows.py --node C:/path/to/node.exe --node-license C:/path/to/NODE-LICENSE --directory C:/projects/dolores/output/hc00/fresh-bundle
```

Its receipt records startup, working set, short idle sample, shutdown and WebView2
registration. It is not rendering evidence. TypeScript transformation is probe
tooling for the pinned inbox source; HC03 production packaging emits built JS.

`contracts.mjs` freezes wire/storage DTOs. `baseline.json` pins public packages and
selected Codex schemas. Refreshing is a reviewed change, not an ordinary test:

```powershell
codex app-server generate-json-schema --out output/hc00/codex-schema
python scripts/capture-harness-baseline.py
```

Capture reads public manifests and generated schemas, not accounts or histories.
Peer checks do not certify runtime behavior. The core graph has no stock agent
loop; the vendor notice describes the exact upstream inbox used in the probes.
