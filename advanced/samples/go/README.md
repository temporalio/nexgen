# Go samples

See the [protobuf example](protobuf/README.md) to generate Nexus bindings from a
service definition using Buf or protoc.

## WIT samples

WIT-generated packages live in directories such as `protobackedshowcase/` and
`protooneof/`. Hand-written converters live in [`support/`](support/) for
ordinary Nexus samples and [`systemsupport/`](systemsupport/) for System Nexus
samples. Workflow service is validated inside the real SDK instead; see
[SDK integration](../../sdk/README.md).

The models-only notification sample generates System Nexus implementations in
`notificationservice/` and unprefixed aliases in `notificationservice_facade/`
without selecting a caller target. Its SDK transfer converters encode success
values and source context as Temporal payloads and convert failure cases to
Temporal failures. `protooneof/` and `protogeneric/` exercise related conversion
paths with optional oneofs, nested generic records, and single-value `Payloads`
carriers.

## Using the support package

In your own project, create a
**distinct Go package outside the directory passed to `--output`**. Pass the
package's **full import path** (from its Go module and package directory), not a
`.go` filename, as `--support-package`. Generated code imports it as `support`;
its converters must be exported and accept/return the types used by generated
calls such as `support.DurationToProto(value)`. Implement both conversion
directions. Ordinary protobuf-backed models use the public transfer converter
API; their conversion callbacks receive no data converter. Converter-dependent
sample support, such as failure conversion, uses a fixed default encoding
policy. With `--system-nexus`, generated callbacks receive the SDK's system
Nexus configuration and pass its data converter to support functions, such as
`support.DurationToProto(cfg.DataConverter, value)`. An explicit
`go-from`/`go-to` name in WIT is used exactly as spelled, so it also must be
exported. Do not import the generated package from support or you will create an
import cycle.

For example, this repository's [`go.mod`](go.mod) and [`support/`](support/)
make the import path `go.temporal.io/sdk/advanced/samples/go/support`. From the
repository root, generate its `proto-backed-showcase` example with:

```sh
cargo run --features advanced -- go advanced/samples/inputs/proto-backed-showcase.wit \
  advanced/samples/inputs/deps \
  --descriptors advanced/samples/descriptors/temporal_api.bin \
  --support-package go.temporal.io/sdk/advanced/samples/go/support \
  --targets workflow --output advanced/samples/go/protobackedshowcase
```

The System Nexus sample support source imports `go.temporal.io/sdk/internal`
because it lives under the SDK module tree; a project in another module cannot
copy that import unchanged. Adapt those conversions using APIs available to your
module. For `@nexus.source`, write the helper call without the package prefix.
The sample uses `go="WorkflowNamespace(ctx)"`; generated code calls
`support.WorkflowNamespace(ctx)`. The System Nexus support helper calls
`internal.GetWorkflowInfo(ctx).Namespace`. Run the sample tests after generation
with:

```sh
go test ./...
```

Other projects can run `go test ./...` from their module root. See
[the WIT guide](../../../GUIDE.md#go) for support contracts and
[`@nexus.facade`](../../../GUIDE.md#nexusfacade) for facade generation. JSON
Schema generation does not need user support.
