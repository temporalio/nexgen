# Contributing

Run `cargo validate` before pushing; it validates Rust, Markdown formatting, and
all five language sample projects. Run `cargo fmt-markdown` to rewrap Markdown
you have edited. Follow the generated sample guidance in [AGENTS.md](AGENTS.md).

## Local setup

Install [mise](https://mise.jdx.dev/getting-started.html), then run:

```sh
mise trust
mise install
```

Activate mise in your shell, or prefix repository commands with `mise exec --`.
`mise.toml` specifies the required global toolchains and Markdown formatter. CI
installs these before validation; local developers must install them explicitly.
Sample generation and validation still install project dependencies through npm,
uv, and the native build tools as needed.

## Running tests

`cargo test --all-features` runs the Rust-only suite, including parsing,
planning, CLI behavior, and generated-source assertions for every language. It
does not require Python, Node, Go, Java, or .NET tooling.

File-backed rejection tests live in
[`advanced/samples/invalid/`](advanced/samples/invalid/README.md). Add an input
and a TOML expectation to test a compiler failure without embedding WIT in Rust.
Run `cargo test --all-features --test compiler_failures` for the fixture suite.
Focused pass-level unit tests can remain alongside their implementation.

Use `cargo validate <language>` to validate one language: `rust`, `python`,
`typescript`, `go`, `java`, or `dotnet`. Each non-Rust stage checks generated
sample freshness, runs the sample projects' native checks, and exercises
generated-code regressions using the applicable compilers, formatters, and
runtimes. .NET, Go, Java, Python, and TypeScript validation also check JSON
Schema conformance cases, format and pattern corpora, and generated-output
compilation probes.

Toolchain tests are integration-test targets in the `nexgen-validation-tests`
package under `validation-tests/`. For focused debugging after dependencies are
installed, use Cargo's test selection:

```sh
cargo test -p nexgen-validation-tests --test python
cargo test -p nexgen-validation-tests --test python union_serializer -- --nocapture
```

The workspace's default members are `nexgen` and `xtask`.
`cargo test --workspace` explicitly includes the toolchain tests and requires
all language toolchains.

Use `cargo validate conformance` to compare JSON Schema behavior across C#, Go,
Java, Python, and TypeScript. It requires all five toolchains and checks
acceptance, validation errors, and serialized values against expected results
and across backends. It also checks that declared divergences remain necessary.
These checks use unformatted generator output so formatters cannot hide syntax
defects. `cargo validate` runs all language stages followed by this
cross-language check.

Validation writes per-stage logs to `target/validate-logs/`. Use `--verbose` to
also see command output in the terminal.

### SDK compatibility

The SDK compatibility workflow regenerates System Nexus bindings and executes
real workflow-service tests in the Go, Python, TypeScript, .NET, and Java SDKs.
Run the same checks locally:

```sh
cargo validate sdk-go --verbose
cargo validate sdk-python --verbose
cargo validate sdk-typescript --verbose
cargo validate sdk-dotnet --verbose
cargo validate sdk-java --verbose
```

These stages are opt-in locally, not part of bare `cargo validate`: they
initialize pinned SDK submodules and download native dependencies. Install
`protoc` (CI uses 23.x) and the relevant toolchains first. SDK builds also need
a C/C++ compiler and CMake. Each run builds this worktree's nexgen with
`advanced` enabled; no published nexgen binary is used. SDK versions are the Git
submodule pointers under `advanced/sdk/repos/`, not floating branches. Logs
record the selected commit. Detached test worktrees and generated output are
kept under `target/sdk-validation/` for debugging. Dependency checkouts and Go's
module cache are never modified.

[`advanced/sdk/`](advanced/sdk/README.md) owns the SDK-native workflow-service,
notification-service, and stream-service WIT and companion support changes. They
are staged verbatim, including local uncommitted edits; there are no
sample-specific annotation rewrites or separate workflow-service sample outputs,
test endpoints, or fake SDK compilation checks. The other advanced samples
retain generic compiler and conversion coverage. Review-only snapshots under
`advanced/sdk/generated/` are configured in `advanced/sdk/examples.toml` and
refreshed by `cargo build-examples`; they are not standalone compilation or
runtime tests.

Each stage runs the SDK's native test command, including Python's concurrent
destination storage routing and .NET replay. See the fixture README for
dependency updates, ownership, and test coverage.

#### Coordinating SDK changes

Every nexgen change that requires SDK changes must have a corresponding PR in
each affected SDK. Stack each additional SDK PR on the previous pending PR for
that SDK, keeping each nexgen change's integration work in its own layer. Use
`gh stack` to manage the stack and pin the SDK submodule to its published tip
for nexgen validation. Do not collect SDK fixes in validation-time patches or
unreviewed integration commits.

Keep the stack pending while its nexgen, WIT, and Core dependencies are
unreleased. Once nexgen releases, update the canonical API WIT, pull that API
revision into Core, and update the SDK stack with the released nexgen and Core
pins. Regenerate and validate the bindings, then complete the SDK PRs in
dependency order through the batch. Advance nexgen's SDK submodule back to SDK
mainline once the batch has landed.

Public-facing changes need a [changelog fragment](changelog/README.md).

## Preparing a release

From a clean worktree, run:

```sh
python3 scripts/prepare_release.py 0.3.0
```

The script creates or resumes `chore/release-0.3.0`, updates the crate and
lockfile versions, verifies the lockfile, assembles a dated release section, and
consumes fragments. It regenerates samples, commits the release changes, pushes,
and opens or reuses the release PR. Empty releases are allowed.
`--date YYYY-MM-DD` overrides the release date. Resuming a prepared release
preserves its changelog and any later fragments. Release PRs use the
`skip-changelog` label because they consume existing entries.

After merging, run the **Create Release** workflow from main. It uses the shared
tool to extract the completed changelog section for the draft GitHub release,
attaches binaries, and publishes the crate.

GitHub Actions checks out a pinned SDK Rust revision to build only the shared
changelog CLI for fragment validation and release-note extraction. Local release
preparation needs no SDK Rust checkout; Nexgen has no Core submodule. Keep the
SDK Rust revision pins in the changelog and Create Release workflows consistent.

CI validation and release jobs use the Rust compiler version pinned in
`mise.toml`. Change the compiler version there so validation and publishing stay
in sync.
