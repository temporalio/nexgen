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

From the nexgen repository root, install the check plugin with
`cargo install --path . --locked --bin buf-plugin-nexgen`. In the repository
that owns the contract, add the plugin and its rule to `buf.yaml`. This preview
uses binary protobuf for the plugin exchange, as requested by `buf breaking` in
Buf 1.76.0.

```yaml
version: v2
breaking:
  use:
    - NEXUS_OPERATION_NAME_NO_DELETE
plugins:
  - plugin: buf-plugin-nexgen
```

Run `buf breaking --against <published-input>` on the files defining the Nexus
contract. The rule checks for removed service and operation name pairs among
their unary RPCs. It uses the generator's defaults and name overrides. An RPC
rename passes this rule when it preserves the published Nexus name. Buf's `FILE`
rules can still flag the rename as a protobuf API change. Choose the files to
check in Buf's input or with `--path`.

For a local Wasm check, build with
`cargo build --locked --target wasm32-wasip1 --bin buf-plugin-nexgen` using a
Rust toolchain with that target installed. Point `plugins` in `buf.yaml` at the
resulting `buf-plugin-nexgen.wasm` file.
