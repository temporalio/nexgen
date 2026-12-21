# Generate Go Nexus bindings from protobuf

[approval.proto](proto/approvals/v1/approval.proto) defines two Nexus services,
`ApprovalService` and `ApprovalAuditService`. Both import their request and
response types from
[approval_messages.proto](proto/messages/v1/approval_messages.proto). Both
inputs and the generated Go files are included in this repository.

From the nexgen repository root, run the following with Buf, Go, and Cargo
installed. Running the integration test also requires the Temporal CLI on
`PATH`.

```sh
cd samples/go/protobuf
buf generate
go fmt ./...
go test -tags=integration -count=1 -v .
```

Buf runs the two plugins in [buf.gen.yaml](buf.gen.yaml). The Go plugin writes
the message types in [messages/v1](messages/v1/approval_messages.pb.go). The
nexgen plugin writes both services to
[approvals/v1/nexus/approval.pb.go](approvals/v1/nexus/approval.pb.go).

The [integration test](approval_test.go) starts a temporary Temporal server. One
workflow calls `GetApprovalStatus` and `ListApprovalEvents` using the generated
references. The test checks routing, protobuf payload types and encoding, both
audit events, and the exact 64-bit revision.

## Generate with protoc

With both plugin binaries on your PATH, the equivalent protoc command is:

```sh
protoc -I proto --go_out=. \
  --go_opt=module=samples/go/protobuf \
  --nexgen_out=. --nexgen_opt=lang=go \
  proto/approvals/v1/approval.proto proto/messages/v1/approval_messages.proto
```

Build the plugin with `cargo build --bin protoc-gen-nexgen`. For each requested
file declaring services, the plugin writes one `nexus/<proto-stem>.pb.go`
beneath the source-relative directory containing all its services and unary
RPCs. The Go package name is the last non-version component of the protobuf
package, lowercased, plus `nexus`. For example, `approvals.v1` becomes
`approvalsnexus`. Version components include `v1`, `v1alpha1`, and `v1beta2`. If
the protobuf package is empty or contains only versions, the Go package is
`nexusbindings`. Files containing only messages produce no Nexus binding. By
default, the Nexus service name is the full protobuf service name (for example,
`approvals.v1.ApprovalService`), and each operation uses its RPC method name
(for example, `GetApprovalStatus`). Import `nexusannotations/v1/options.proto`
and set `(nexusannotations.v1.service).name` or
`(nexusannotations.v1.operation).name` to override the corresponding wire name.
For a worker registered under a short service name, set the service option to
that exact name.

## Generate a subset of services and operations

Use the
[Nexus protobuf annotations](https://github.com/nexus-rpc/nexus-proto-annotations)
to tag services and RPCs. With Buf, add `buf.build/temporalio/nexus-annotations`
to the contract's `buf.yaml` dependencies and run `buf dep update` to resolve
the import.

```proto
syntax = "proto3";

package approvals.v1;

import "messages/v1/approval_messages.proto";
import "nexusannotations/v1/options.proto";

service ApprovalService {
  option (nexusannotations.v1.service).tags = "public";

  rpc GetApprovalStatus(messages.v1.GetApprovalStatusRequest)
      returns (messages.v1.GetApprovalStatusResponse) {
    option (nexusannotations.v1.operation).tags = "read";
  }
}
```

Set filters on the nexgen plugin entry in `buf.gen.yaml`. Use a dedicated output
directory when generating different subsets.

```yaml
version: v2
plugins:
  - local: protoc-gen-nexgen
    out: gen/public
    opt:
      - lang=go
      - include-service-tags=public
      - exclude-service-tags=experimental
      - include-operation-tags=read
      - include-operation-tags=audit
      - exclude-operation-tags=internal
```

Each include list accepts any matching tag. Exclusion takes precedence, and the
service and operation filters each match tags on their own declarations. Here a
service needs `public`, then its RPC needs `read` or `audit`. A service with
`experimental` or an RPC with `internal` is omitted. If filtering leaves a
service with zero RPCs, nexgen omits that service. With no filter options,
nexgen generates all declared services and RPCs as before.

With `protoc`, pass each filter as its own `--nexgen_opt`, for example
`--nexgen_opt=include-operation-tags=read`. Repeat the option for more tags.

## Check published Nexus names with Buf

Build either checker from the same nexgen revision used for code generation.
Both register `NEXUS_OPERATION_NAME_NO_DELETE`, so select one checker per
`buf.yaml`.

### Build the Go checker

From the nexgen repository root, build the Go checker for Buf's WebAssembly
runtime.

```sh
GOOS=wasip1 GOARCH=wasm go -C tools/buf-plugin-nexgen build -mod=readonly \
  -o "$PWD/buf-plugin-nexgen.wasm" .
```

### Build the Rust checker

For a native executable on `PATH`, run
`cargo install --path . --locked --bin buf-plugin-nexgen` from the repository
root. For Wasm, install the `wasm32-wasip1` Rust target and run
`cargo build --locked --target wasm32-wasip1 --bin buf-plugin-nexgen`. The Rust
checker uses binary PluginRPC, as exercised with Buf 1.76.0.

### Configure the check

Place either Wasm artifact beside the contract repository's `buf.yaml` as
`buf-plugin-nexgen.wasm`, or set `plugin: buf-plugin-nexgen` for the native
executable. Keep any existing breaking rules in the `use` list.

```yaml
version: v2
breaking:
  use:
    - NEXUS_OPERATION_NAME_NO_DELETE
plugins:
  - plugin: ./buf-plugin-nexgen.wasm
```

Run `buf breaking --against <published-input>` on the Nexus contract. The rule
compares the service and operation names of unary RPCs between the two schemas.
An RPC rename passes the name check when an override preserves the published
Nexus name. Buf's `FILE` rules can still flag the protobuf rename if enabled.
The checker uses the files selected by `buf breaking`. Generation tag filters in
`buf.gen.yaml` apply to the bindings emitted by `buf generate`.

### Run the check in CI

Pin Buf and provide the same `.wasm` artifact to each check runner. The check
job can run with Buf and the artifact alone. A published check plugin can also
be referenced by its Buf Schema Registry name under `plugins` and pinned in
`buf.lock` with `buf plugin update`.

Compare changes against the last published Nexus contract. Use a release tag
that can reproduce the protobuf build, or save a Buf image at publish time with
`buf build -o published-nexus.binpb`. The image includes the annotation schema
and other imports. Scope the check to the files that declare the Nexus contract
when the repository also contains unrelated gRPC APIs.

```sh
buf breaking --path proto/approvals --against published-nexus.binpb
```

When changing the naming rules, run the parity tests from the nexgen repository
root. They compare the Go Wasm checker and Rust native checker against the names
resolved by code generation.

```sh
cargo test --locked --all-features --test buf_nexus_breaking -- --ignored
```

Set `NEXGEN_TEST_BUF_PLUGIN_WASM` to the Rust Wasm artifact to run the same
comparison with the Rust Wasm checker.
