# Try the Go protoc plugin

`protoc-gen-nexgen` generates Go Nexus operation references from a protobuf
service. Each reference uses the request and response types from your regular
`protoc-gen-go` build.

## Generate with Buf

With Buf, Go, and Cargo installed, run from the nexgen checkout:

```sh
cd spikes/proto-go
buf generate
```

[`buf.gen.yaml`](buf.gen.yaml) runs both plugins locally, using the versions
from this checkout's Go and Cargo manifests. The generated Go types and Nexus
bindings land in `target/proto-go-buf/` at the repository root, leaving the demo
sources untouched. This step does not need `protoc` or a Temporal server.

## Generate with protoc

From the nexgen checkout, build the plugin and try it on the approvals service.

```sh
cargo build --locked --features advanced --bin protoc-gen-nexgen
mkdir -p target/proto-go-preview
protoc -I spikes/proto-go/proto \
  --plugin=protoc-gen-nexgen=target/debug/protoc-gen-nexgen \
  --nexgen_out=target/proto-go-preview --nexgen_opt=lang=go \
  spikes/proto-go/proto/approvals/v1/approval.proto
```

The output is `target/proto-go-preview/bindings/approval_nexus.pb.go`. To try
your own schema, point `protoc` at the `.proto` that defines your service and
include any import roots with `-I`. Put `protoc-gen-nexgen` on `PATH` to omit
the explicit `--plugin` path. You can run `--go_out` in the same invocation.

This preview takes one service with unary RPCs per invocation. It writes
`bindings/<proto-name>_nexus.pb.go` under `--nexgen_out` and uses the service
and RPC names from the `.proto` as the default Nexus wire names. Set
`(nexus.v1.service).name` on the service to override its Nexus wire name. The
output layout is for this preview.

## Run the round-trip test

Run `spikes/proto-go/run.sh` from the checkout to generate the bindings and
message types together, then make a Nexus call against a local Temporal dev
server. The demo uses `protoc`, Go, the Temporal CLI, and Python 3.
