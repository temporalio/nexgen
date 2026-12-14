# Generate Go Nexus bindings from protobuf

The approvals service imports its request and response from a second protobuf
file. Run the following from this directory to regenerate the checked-in Go
message types and Nexus operation references using Buf, Go, and Cargo.

```sh
buf generate
go fmt ./...
```

Buf runs the two plugins in [buf.gen.yaml](buf.gen.yaml). The Go plugin writes
the message types in `messages/v1/`. The nexgen plugin writes
`approvals/v1/nexus/approval.pb.go`. Its
`approvalsnexus.ApprovalService.GetApprovalStatus` operation reference uses
those Go types directly.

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

## Run a Nexus call

With the Temporal CLI on your PATH, run:

```sh
go test -tags=integration -count=1 -v .
```

The test starts a temporary Temporal server, registers the approvals endpoint,
and calls the operation from a workflow. It verifies the protobuf type names and
encoding in history and checks the full 64-bit response value.
