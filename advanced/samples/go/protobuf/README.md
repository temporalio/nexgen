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
`bindings/approval_nexus.pb.go`. Its `ApprovalService.GetApprovalStatus`
operation reference uses those Go types directly.

With both plugin binaries on your PATH, the equivalent protoc command is:

```sh
protoc -I proto --go_out=. \
  --go_opt=module=go.temporal.io/sdk/advanced/samples/go/protobuf \
  --nexgen_out=. --nexgen_opt=lang=go \
  proto/approvals/v1/approval.proto proto/messages/v1/approval_messages.proto
```

Build `protoc-gen-nexgen` with the `advanced` Cargo feature. The plugin accepts
one service with unary RPCs per invocation. The service and RPC names are the
default Nexus wire names. Set `(nexus.v1.service).name` to override the service
wire name.

## Run a Nexus call

With the Temporal CLI on your PATH, run:

```sh
go test -tags=integration -count=1 -v .
```

The test starts a temporary Temporal server, registers the approvals endpoint,
and calls the operation from a workflow. It verifies the protobuf type names and
encoding in history and checks the full 64-bit response value.
