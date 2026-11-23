# Dolores DSH compatibility

HC00 is an isolated feasibility suite. It does not activate plugins in Dolores or
modify a user profile. The [protocol](../../docs/design/harness-compatibility-protocol.md)
separates tested probe behavior from production work in HC01–HC08.

Use Node **24.22.1**, npm, Rust MSVC and Python on Windows. From the repository root:

```powershell
npm ci --ignore-scripts --no-audit --no-fund --prefix adapters/dsh
cargo build --locked --manifest-path adapters/dsh/probes/native/Cargo.toml
node --experimental-transform-types --test adapters/dsh/probes/*.test.mjs adapters/dsh/transport/*.test.mjs adapters/dsh/runtime/*.test.mjs
cargo clippy --locked --manifest-path adapters/dsh/probes/native/Cargo.toml -- -D warnings
```

`HC00_NATIVE` can select another build of the fixture. Tests retain synthetic
journals under ignored `output/hc00/`. They call no model or IM provider. The
fixture is an isolated Cargo workspace; production build behavior is unchanged.
Fault injection is restricted to this executable.

The HC03 JavaScript peer in `transport/` and Windows Rust supervisor negotiate
the frozen Hello contract and exchange bounded, correlated frames. The
`runtime/` broker gives the pinned Cordis worker its own diagnostic stdout and
stderr. Its IPC channel carries frames to the broker. The first native service
reports the loaded Session, projection and AgentRegistry components. The loader
can mount an immutable package using ordered insertion layers, with pinned peer
resolution and Cordis disposal on failure or unmount. The native factory flushes
accepted session events through the native SQLite journal before admitting a turn
or active steering.
The Windows tests exercise rollback after a sequence gap, an identical retry,
and rejection of a changed duplicate. The session query service supports exact
live reads and installation-scoped retained pages with segment and sequence
provenance.

Stage a fresh runtime using the pinned Node executable, full upstream license and
a local npm CLI. The helper installs production dependencies from the frozen
lockfile with package scripts disabled, retains their notices and emits a file
digest inventory. The staging helper checks the digest of the full license from
the [pinned Node source tag](https://github.com/nodejs/node/blob/v24.22.1/LICENSE).
The Windows desktop build can include that verified directory.

```powershell
python scripts/stage-dsh-runtime.py --node output/hc00/node.exe --node-license output/hc00/NODE-LICENSE --npm-cli C:/path/to/npm/bin/npm-cli.js --directory output/hc03/fresh
$env:DOLORES_DSH_TEST_NODE = (Resolve-Path output/hc00/node.exe).Path
$env:DOLORES_DSH_TEST_RUNTIME = (Resolve-Path output/hc03/fresh/runtime).Path
python scripts/fetch-plugin-corpus.py --dsh-runtime-fixtures --directory output/hc03/public-fixtures
$env:DOLORES_DSH_FIXTURE_CORPUS = (Resolve-Path output/hc03/public-fixtures).Path
cargo test -p dolores-flutter-bridge dsh_transport --lib -- --include-ignored --test-threads=1
python scripts/desktop.py build --dsh-runtime output/hc03/fresh/runtime
```

The opt-in tests launch disposable owned process trees and use the selected
pinned runtime. The corpus command downloads the original `tool-todo`,
`session-title` and `persona` archives and checks their pinned integrity. The
native test supplies literal configuration through a fixture composition and
retains the package bytes. The broker test can also use the checkout dependencies when
`DOLORES_DSH_TEST_RUNTIME` is unset.

In Settings → Connections → Plugins, enable the retained version, then choose **Start
services** in the chat that should own plugin turns. Start runs the bundle's
entrypoints under the Windows user account. **Stop services** leaves the selected
version enabled. Start a required provider in the same chat before starting its
consumer. Dolores pins the provider's active revision for that mount. Stop,
disable, removal and revision changes stop dependent services first. Other
mounts in the chat keep running during ordinary dependency shutdown. Quit
and the last unmount close the worker. The Windows release workflow stages
this runtime and includes it in the
[verified ZIP and installer](../../docs/design/installers.md).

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
