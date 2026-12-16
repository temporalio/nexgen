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
(for example, `GetApprovalStatus`). Import `nexus/v1/options.proto` and set
`(nexus.v1.service).name` or `(nexus.v1.operation).name` to override the
corresponding wire name. For a worker registered under a short service name, set
the service option to that exact name.
