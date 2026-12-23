# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.18] - 2026-12-23

### Added

- Add `@nexus.impl` on System Nexus resource methods, which then call an SDK support function in place of their operation. Only Python generates it.
- `@nexus.impl` also works on a function that returns a resource, on a generic output, and on a method with poll iterators, which then call the support function.

### Changed

- The Stream SDK fixture uses `@nexus.impl` for a sync `append` and an async `flush` that reports the refusals of one Producer, and only Python generates it.

## [0.2.17] - 2026-12-18

### Fixed

- Java and Go System Nexus models no longer require the data converter when no field uses it.

## [0.2.16] - 2026-12-17

### Added

- Java System Nexus generation now lists the top-level models of an interface without operations in `system-nexus-roots.txt`. A top-level model is a proto-backed record that no other declared type references. An SDK can then accept a System Nexus envelope that holds one of these models, such as a notification-service request.
- Generate Go System Nexus registry entries that find an operation's serialization context from its protobuf request. Each Go `@nexus.serialization-context` helper now needs a `<helper>ForProto` function beside it.

### Fixed

- Render `@nexus.doc` on Java variants and their cases, including `java` overrides. Java emits Javadoc on the variant class, and on the `Tag` constant and the factory method of each case.
- Java proto-backed models now reject a missing required oneof or generic payload carrier, and a generic `Payloads` carrier with more than one payload. Encoding a selected oneof case that holds `null` fails unless a generic carrier holds the case value.

## [0.2.15] - 2026-12-04

### Added

- Generate Java models, resources, and workflow APIs from WIT, with protobuf transfer converters, typed method references and name-based overloads, and generated options for record-input operations.
- Add Java `@nexus.merge-from-function` hooks so typed workflow calls can resolve request fields from callable metadata. Signal-with-start can derive its workflow ID from the bound workflow reference and defaults to the calling workflow's task queue.
- Generate typed Java System Nexus interceptors with context propagation and destination storage routing. Run `cargo validate sdk-java` to exercise the generated API in the Java SDK.
- Generate operation-specific Python System Nexus client outbound interceptor hooks using typed Nexus input envelopes and operation handles, preserving call options, generic response types, and retry identity.

### Changed

- Let Go report invalid System Nexus helpers and duplicate generated names.
- Use `after_offset` to resume Stream reads after the last Record. Empty pages keep the same offset.
- Give Workflow producers a task id so a later task cannot supersede an earlier task’s Records.

### :boom: Breaking Changes

- Generating Java from WIT now requires `--support-package` to name your helper class. Java JSON Schema generation does not require this flag.

### Fixed

- Correct Python poll iterator documentation for continuation and resume.
- Go models pass the value of an optional generic payload field, such as `SourceContext`, to the data converter, not a pointer to it. A `[]byte` or proto message value now uses its own payload converter, and a payload with that encoding from another invocation decodes without an error.
- A resource returned from a proto response keeps `false` from a field without presence, such as `created` of a Stream create, in place of `None` or `null`. The result model now requires such a field, so Python and TypeScript reject an empty required string.

## [0.2.14] - 2026-11-25

### Added

- TypeScript, Go, and .NET operation registries support `@nexus.storage-target` helpers for destination-aware external-storage routing, independently of the storing worker's namespace.
- Go System Nexus models-only interfaces can generate facades without the workflow target.
- Python operation registries support `@nexus.storage-target` helpers for destination-aware external-storage routing, independently of the storing worker's namespace.
- Add SDK integration CI and local `cargo validate sdk-go`, `sdk-python`, `sdk-typescript`, and `sdk-dotnet` stages that regenerate bindings from the current nexgen source and SDK-native workflow-service WIT/support, then execute real SDK workflow tests instead of standalone workflow-service samples.

### Changed

- Go models-only WIT outputs use the interface name instead of `api.go` when available.
- Shared compiler error kinds now carry the target language instead of using Python-, Go-, Java-, or .NET-specific variants; Go naming conflicts are reported as name conflicts rather than unsupported types, and package/namespace configuration errors share an output-namespace error kind.

### :boom: Breaking Changes

- A resource method no longer takes a parameter in a target where its request field has a `@nexus.source`, and the source fills the field. A field can now have a `@nexus.source` in one target and a `@nexus.default` in the other.

### Fixed

- Go protobuf oneof converters use the emitted case type names in System Nexus mode.
- Validate incompatible WIT annotations through the annotation catalog, including unused declarations and linked packages, with language- and target-aware conflict rules.
- Go variant case structs now document their generated `Value` fields.

## [0.2.13] - 2026-11-19

### Added

- `@nexus.close` marks the method that ends a resource. Python calls it at the end of `async with`.
- WIT records can explicitly declare generic dependencies with `@nexus.generic "body-t"`, including phantom parameters that add no wire fields. Dependencies propagate through containing models, operations, and resources; resource constructor fields no longer implicitly make records generic.
- Generate Go notification-service models with generic success and source-context payloads, protobuf oneof conversion, and SDK transfer-type converters for models-only exports.
- `@nexus.api-omit` on an operation hides that operation's public top-level function and its export for the named `targets` (default is every target). The operation stays registered, stays in the generated service, and stays bindable by resource methods, so it is reached through its resource.
- In Python, a generic resource's ref takes the resource's type parameters, so `get_stream(ref)` infers the handle's type from a `StreamRef[Turn]` and reads `Turn` bodies. The ref carries its type argument in memory only, so its wire message, equality and repr do not change.
- `@nexus.api-omit targets="workflow"` or `targets="client"` on a resource method leaves the method out of the resource class of that target, in Python, TypeScript and .NET. The operation stays in the service and in the other target. Without its `@nexus.close` method, the Python resource of that target is not a context manager. nexgen refuses the directive on a method without one target, and Go refuses a method omitted for the Workflow target.
- `@nexus.poll` also generates the Python poll iterators on each Workflow resource method that binds the operation. Each page is the call of the Workflow method. `targets` is optional, and `targets="client"` keeps the iterators out of Workflow code. Both targets import `PollIterator` from one `_poll.py` module next to the models.

### Changed

- Python sample projects and generation validation now require Python 3.11 or newer, matching the current Temporal Python SDK.
- Generated Go variants now document their marker methods and assert at compile time that each case implements the variant interface.

### :boom: Breaking Changes

- A Python resource method `<method>` whose operation has `@nexus.poll` gives its short name to the iterator that callers should use first. With `items`, `<method>` yields each item, `<method>_pages` yields each page, and `<method>_page` sends one request, in place of `iter_<method>_items`, `iter_<method>` and `<method>`. Without `items`, `<method>` yields each page and `<method>_page` sends one request. The client extension keeps `iter_<name>` and `iter_<name>_items`.
- Python and .NET System Nexus interceptor terminals now require direct SDK scheduling instead of a generic System Nexus interceptor chain. Unknown System Nexus operations fail in Python, .NET, and TypeScript; .NET operations with generic request or response models fail until operation-specific interception supports them.

### Fixed

- In Python, the client target modules import `temporalio.client` only for type checking. An SDK client can inherit the generated extension without a circular import.
- Go now emits the SDK-style `NOTE: Experimental` on annotated records, variants, workflow functions and their options types, and corresponding facade declarations, even when there is no authored documentation.
- Go now emits `@nexus.doc` comments on unexported records, their fields, and sourced fields, as well as on resources and resource methods. Go facades also retain authored docs on resource and variant case aliases.
- A Python resource method with an optional parameter named after a defaulted request field sends the default when the caller passes no value. The default is not evaluated when the caller passes one.
- Python backend planning now rejects partial or ambiguous declared runtime-type sources on callable generic resources instead of silently disabling ref-based inference.
- A `list<u8>` case of a variant with `@nexus.proto` is the proto `bytes`, an enum case of a proto oneof is its bound WIT enum, and a resource method parameter named after a proto oneof binds to the record field of that oneof.
- A `list<u8>` resource method parameter that fills a proto `bytes` field is the proto `bytes`, like that field.
- Use mise's built-in .NET backend in shared mode so validation can discover all required test runtimes.

## [0.2.12] - 2026-11-10

### Added

- Go WIT workflow API generation supports `@nexus.facade go="..."` alongside `@nexus.namespace go="..."` to generate a facade of type aliases and forwarding functions. Implementation and facade files are emitted side by side for placement into their respective packages.
- `@nexus.fallback` on a case of an enum with `@nexus.proto` decodes a protobuf number that the enum doesn't know as that case, in Python, TypeScript and .NET. Without it, Python still raises on such a number.
- Generated Go implementation docs link to facade exports with an `Exposed as` paragraph when a facade is generated.
- Go declaration docs start with their exported API names, and operation options describe the operation they configure.
- Python adds a Workflow `get_<resource>` factory. It returns the handle for an existing resource from its ref, with no call.
- `@nexus.flatten-in-api` on a request field makes that call take the fields of its record. Go refuses it.
- A resource that uses a type parameter, also through its records, is generic in it with no annotation, as in `Stream[Turn]`. The `--system-nexus` interceptors keep its type arguments.
- Go workflow System Nexus bindings generated into the SDK's internal package can opt into context propagation with `@nexus.context-propagation go="request.headers"`, using the existing workflow interceptor header API.
- Add Go SDK System Nexus interceptor generation with typed request pointers, forwarding and terminal methods, resolved service/operation dispatch, and facade aliases. Operation-specific hooks expose the request without Nexus scheduling options or transport headers; middleware owns propagation through the optional request header map. Standalone test terminals embed a runtime interface with an ExecuteNexusOperation method, with host declarations grouped under Test-only adapters.
- `@nexus.poll` on an operation generates a Python `iter_<name>` iterator in the client target, on the client extension and on each client resource method that binds the operation. A support helper turns each request and response into the next request, or into `None` to stop. The directive needs `targets="client"`.
- `@nexus.api-omit` takes `targets` to omit a field from some targets only, and refuses a required field that isn't a list.
- Each Python client call takes `rpc_metadata` and `rpc_timeout`, and passes them to the `start_operation` of its Nexus client. The methods of a client resource take them too. nexgen refuses a request field or method parameter with one of these names in the client target.
- Python System Nexus client APIs can be generated with `--targets client --system-nexus`, alone or alongside workflow APIs. Client extensions use typed SDK operations and preserve service-bound clients on resource handles.
- `@nexus.source` and `@nexus.default` support target-specific expressions, including repeated directives with disjoint target sets.
- `@nexus.varargs` makes a Python resource method take the items of a list as positional arguments, and a list of a flattened one-field record takes that field's values. A resource method also has the type of its operation's output transform.
- `@nexus.poll items="<field>"` also generates a Python `iter_<name>_items` iterator, which yields the items of each page that `iter_<name>` reads. It is a `PollIterator`, whose `next_request` is the request to resume with. With `python-resume="<helper>"`, it resumes after the last item that the iterator yielded. Without it, it reads that item's page again.

### Changed

- Python resources with methods are plain classes, so the payload converter refuses them. Pass the identity fields, such as the stream sample's `StreamRef`, and build the handle again with the factory. A resource with no methods stays a dataclass.
- Mixed JSON/protobuf record nesting is rejected for every target, including model-only modules and JSON resource-result constructor fields. Independent JSON and protobuf operations may still share a service.
- Generated C# now targets .NET 7 (`net7.0`, C# 11) or later, down from .NET 8; the C# samples are tested on .NET 7, 8, and 10.
- Added a guide to using generated C# on older .NET platforms (.NET Core 3.1, .NET Standard 2.0, .NET Framework 4.6.2).
- The `stream-service` sample's Python project installs the Stream protos of `temporalio/api#895` into `temporalio` from a local `temporalio-stream-protos` package, so basedpyright checks the stream service.
- Go System Nexus bindings use SDK internal APIs and visibility-preserving prefixed package-level declarations, and support hand-written helpers in the generated package.
- Restrict WIT .NET namespace and operations-class overrides to System Nexus.
- TypeScript generation with `--format` now uses oxfmt instead of Prettier.
- The workflow-service signal-with-start operation now defaults an omitted task queue to the calling workflow's task queue.

### :boom: Breaking Changes

- Go System Nexus workflow interceptors now receive public options and positional arguments, with resolved function names, and return a workflow Future. Public functions apply defaults before entering the SDK's typed chain or calling the standalone generated terminal; terminal implementations construct requests and adapt results after interception, without a service-name dispatcher.
- Ordinary Go public functions and resource methods inline request execution and result adaptation instead of emitting private operation helpers. Resource methods preserve resource-owned values and use generic Nexus interception rather than the System Nexus free function's typed hook.
- Go interceptor forwarding and terminal implementations are generated as methods for SDK-internal targets and dependency-injected free functions elsewhere, without extra adapter types or facade re-exports. Standalone public functions call the generated terminal with an inline Nexus-client scheduling callback; no execution helper is required in the support package.
- The WIT annotation catalog now checks declared language restrictions and System Nexus requirements before lowering. Unqualified `operations-class` and `poll` annotations fail for unsupported output languages instead of silently doing nothing; explicitly language-scoped values remain valid when generating other languages.
- WIT annotations now reject unknown names, unsupported placements and arguments, duplicate singleton annotations, and duplicate arguments instead of silently ignoring them, including in unused declarations and linked packages.
- Go operation convenience wrappers now take required input fields as positional arguments after the options struct, rather than as options fields. Optional and defaulted fields remain in options structs.
- Replace `--native-api` with `--targets workflow`; omitting `--targets` generates only models and service definitions.
- Rust generation configuration replaces `GenerationMode` with `Vec<GenerationTarget>`; use `generate_source_with_targets` instead of `generate_source_with_mode`.
- Python keeps shared models and service definitions at the root; when both targets are selected, workflow APIs live in `workflow/` and client APIs in `client/`.
- Python model constructors no longer evaluate `@nexus.source` expressions; callers must supply sourced fields explicitly.
- Operations returning resources must return resources owned by their service, including inside result records.
- `@nexus.default` now accepts target-language expressions on non-option fields instead of language-agnostic enum-case names. Generated operation wrappers and resource forwarders initialize omitted arguments inline; supplied nested records pass through unchanged. Constructors and transfer-type encoding/decoding no longer apply defaults, and initialized model fields remain non-nullable.
- Go System Nexus operation requests now use value fields for optional scalar-like types, matching the default-punning options API. Zero values represent omission; optional structs and nested record fields retain their existing representation.

### Fixed

- WIT list and map fields in Python and TypeScript now honor authored optionality instead of gaining implicit empty-collection defaults or optional annotations; required Python collection parameters no longer accept omission or normalize `None` to empty collections.
- Go facades use conventional implementation-package qualifiers and local names for SDK types already re-exported by the facade's package.
- Python generic resource factories require an explicit runtime type to return a concretely typed handle. Omitting a type argument exposes decoded bodies as `object` rather than inferring their type from an assignment.
- Generate missing documentation comments for public Go record structs.
- Go System Nexus bindings no longer export request envelopes or flattened nested records solely because workflow interceptors are enabled.
- Generic resources infer their type parameters from resolved method bindings, including implicit bindings and models-only generation.
- Require System Nexus mode for Go facades.
- Go System Nexus bindings now use the SDK's current context and registry APIs.
- Fix Python secondary fixed-argument callables referencing undefined `args`.
- Resource methods in Go, TypeScript, and .NET use their own identity fields instead of evaluating `@nexus.source` for those request fields.
- Go APIs populate sourced fields for non-protobuf requests.
- Definitions-only generation omits Go workflow APIs and supports Python operations returning protobuf-backed resources.
- Allow non-optional protobuf-backed boolean and numeric fields whose wire defaults are valid API values.
- Make the System Nexus signal-with-start response fields non-optional and resolve its Go future to `workflow.Execution` with the post-interceptor workflow ID and returned run ID.

## [0.2.11] - 2026-10-29

### Added

- `@nexus.doc` on a resource and on a resource method becomes the Python class and method docstring.
- Java `--format` uses preinstalled `google-java-format` from `PATH`, pinned to 1.24.0 in mise; Java sample regeneration uses the same formatter.
- Java formatting includes all `.java` files under the output directory, including handwritten files.
- An operation can return a proto-backed record that holds a resource in one `own<T>` field, in Python, TypeScript, .NET and Go. The resource binds from the record's message, the other fields come from the same message, and the message travels as a wire record with the same name.
- C# generation for JSON Schema input: `nexgen dotnet` emits `sealed record` models with validating `System.Text.Json` converters that aggregate violations into one Temporal `PayloadValidationError`, plus Nexus service interfaces, targeting `net8.0` (C# 12) or later and `Temporalio` 1.19.0.
- `nexgen dotnet` gains `--namespace`, required for JSON Schema input, to set the root namespace for the generated types, and `x-cs-name`, `x-cs-const-name`, and `x-cs-enum-names` override emitted C# identifiers.
- Expose `format_generated_files` so callers can format output independently of generation; Java sample generation now uses the same post-generation formatting stage as the other languages.

### Changed

- Python and .NET `--system-nexus` dispatch sends an operation outside the generated set to the generic hook of the workflow outbound chain (`start_system_nexus_operation` or `ScheduleSystemNexusOperationAsync`), as TypeScript does. Before, it raised an error.
- The `stream-service` sample is now the Stream service WIT of `temporalio-streams`. Its records bind to the Stream protos of `temporalio/api#895`.
- Deprecated C# services and operations now carry a reason, `[Obsolete("This service is deprecated.")]`, instead of a bare `[Obsolete]`, and generated files disable only CS0618, with a comment, and only when something is deprecated.
- Rename the `type-roundtrip` WIT sample to `proto-backed-showcase` to reflect its broader protobuf-backed model coverage.
- Generated C# Nexus service interfaces (`[NexusService]` `I<Name>`) are now `public` without `--native-api`, so a handler or caller in another assembly can implement or call them; with `--native-api` they stay `internal`, behind the generated `<Name>Client` wrapper.
- The `stream-service` sample's `create-stream` returns the `stream` resource, with `created` and `status` on it, not a record that holds it.
- Reject `@nexus.delay-load-temporalio-workflow` outside System Nexus mode; enable `--system-nexus` to use the annotation.
- Global tooling for repository formatting and validation is now declared in `mise.toml` and installed by CI; local developers must install it explicitly with `mise install`.

### :boom: Breaking Changes

- Go operation options now promote `flatten-in-api` record fields directly instead of value-embedding the record. Promoted options follow Go's default-punning convention: empty strings mean omitted, and the optional nested record is omitted when none of its fields are supplied.
- Go models used only as flattened operation-input containers are now unexported; models exposed by other public signatures remain exported.
- Advanced Go generation no longer emits `Typed` operation wrappers such as `SignalWithStartWorkflowTyped`. Use the corresponding regular operation wrapper instead.

### Fixed

- Proto-backed WIT records accept a bare `list<T>` or `map<K, V>` for a repeated or map field. `add-rpc` writes this form, and validation rejected it as a required field.
- Fix .NET conversion between protobuf `bytes` fields and generated `byte[]` model properties.
- In a record with `@nexus.proto`, a WIT `list<u8>` field is accepted for a proto `bytes` field and generated as bytes. In a WIT record without a proto, `list<u8>` is still a list of integers.
- TypeScript generic proto-backed models now provide configurable transfer-converter factories that propagate runtime `TypeInfo` through nested records and `Payload`/`Payloads` carrier fields.
- Go generation now includes imports required by record field type overrides, rather than relying on the field's original type or an unrelated declaration to import the package.
- A Python resource method takes keyword arguments only when a required parameter follows one with a default, and a `list<T>` parameter defaults to empty.
- A protobuf `oneof` case that names a proto-bound WIT record plans as that record, so Python and TypeScript no longer panic on it, and .NET types the case as the record.
- A TypeScript resource method takes `T | undefined` for an optional parameter that comes before a required one, since TypeScript refuses an optional parameter there.
- Python generic protobuf `Payloads` carriers now decode empty envelopes as `None` and reject multiple values with a field-specific `ValueError`, including oneof carriers.
- Python modules no longer import a model that only a docstring mentions, so type checkers report no unused import.
- A TypeScript System Nexus operation that returns a resource builds the resource from the answer, where it cast the answer to the resource type.
- The generated Python `__nexus_operation_registry__` is annotated, so mypy no longer joins the entries of a service with several operations to `object`.
- A Python or .NET operation that returns a resource checks each required resource field that the response fills in, and raises a clear error when the response leaves it empty.
- A .NET resource property gets a `Value` suffix when it has the name of its class.
- The TypeScript `--system-nexus` `interceptors.ts` calls the typed hook of every operation of a service. Before, it called only the hook of the first operation.
- Generated Python, TypeScript, Go, and .NET models now use the authored WIT enum type for protobuf-backed enum fields. Generation rejects bindings with missing or reordered cases or gaps in protobuf numbering.
- The .NET generator now includes experimental API remarks on nested cases of experimental variants and omits the unused `Temporalio.Converters` import from model files.
- WIT `s64` and `u64` are now 64-bit integers on the WIT path, where they were 32-bit. .NET uses `uint` and `ulong` for `u32` and `u64`, and Go keeps signed types. TypeScript keeps `number`, so the JSON matches the other languages.

## [0.2.10] - 2026-10-20

### Added

- Go system Nexus code generation supports `@nexus.serialization-context` helpers and emits an operation registry keyed by wire service and operation names, allowing the SDK to select the serialization context for an operation's nested user payloads.
- Generated Go model types expose value-receiver getters for exported fields, allowing support packages to consume models through interfaces without importing the generated package.
- Go WIT function references support `go-value-type` / `go-args-type` representation overrides and `go-name-extractor` helpers that can resolve registered workflow aliases.
- TypeScript generation now supports the notification-service, proto-generic, and proto-oneof WIT examples, including nested generic protobuf payload carriers, required and optional oneofs, and model-only exports with generic transfer converters.
- Generated TypeScript protobuf helpers now use non-null input/output contracts, and oneof switches fail typechecking when a discriminator or variant case is unhandled.

### Changed

- Generated protobuf-backed Go models used as eligible top-level Nexus inputs or outputs implement `TransferTypeConverter`, deferring model conversion to the SDK. Ordinary Nexus models use the public transfer converter API; system Nexus models receive the SDK-selected data converter with the operation's serialization context applied.
- Generated Go request models expose `@nexus.source` fields as exported fields populated at the operation call site before SDK conversion, making them available to serialization-context helpers.
- Generated TypeScript `requiredField` helpers are now private to the modules that use them, rather than exported from `models.ts`; unused definitions are omitted.
- Go convenience wrappers derive function argument grouping and variadic placement from their signatures and primary role, not argument-field names. Signals retain their name-and-single-payload API through explicit Go representation overrides.
- `cargo test --all-features` no longer requires language-specific toolchains. `cargo validate <language>` now runs that language's generated-code compilation and runtime regressions alongside its sample checks.
- `cargo validate conformance` checks JSON Schema behavior across Go, Java, Python, and TypeScript, and is included in full validation.

### Fixed

- Render `@nexus.doc` on WIT variants and their cases in Python, TypeScript, Go, and .NET, including per-language overrides and protobuf oneof-backed cases.
- Go and .NET now honor `@nexus.default` WIT directives.
- Fix .NET protobuf-backed model conversion for list elements and map values, populating protobuf collections instead of assigning incompatible model collections.
- Fix accidental identifier shadowing in Python transfer converters and Go imports.
- Fix protobuf collection presence metadata; collections don't have presence.
- Preserve `@nexus.doc` on generated Python WIT record classes, including protobuf-backed and empty records.
- Go generation now selects system Nexus behavior with `--system-nexus`, not endpoint names.
- Render `@nexus.experimental` warnings on WIT variants in Python, TypeScript, Go, and .NET without marking individual cases experimental.

## [0.2.9] - 2026-10-12

### Added

- Add multiple proto messages to one WIT scaffold with repeated `add-message --message`, or select all messages in a descriptor-set proto file with `--file`.
- Go WIT generation supports workflow function name extractors, including registered Temporal workflow names.

### Fixed

- Unify `add-message` and both `add-rpc` paths so reconciliation restores missing owned fields and declarations throughout reachable mapped records, validates linked records without editing dependencies, and detects oneof case drift while preserving intentional refinements.
- Preserve explicit proto field mappings when generated names do not round-trip; reject unrepresentable oneof member names instead of emitting an invalid mapping.
- Reconcile existing `add-message` WIT records with selected proto messages, restoring missing records and fields instead of silently returning unchanged output.

## [0.2.8] - 2026-10-09

### Added

- .NET native-API generation now converts protobuf oneof-backed variants and
  generic proto-backed records whose type parameters are carried by Temporal
  `Payload` or `Payloads` fields. Generic models register open generic
  transfer-type converters and require `Temporalio` 1.19.0 or newer. The
  `notification-service`, `proto-oneof`, and `proto-generic` (previously
  `proto-generic-python`) examples are now generated for .NET.

### Breaking Changes

- Materialized JSON Schema `time` and `date-time` offsets are now limited to
  `-14:00` through `+14:00` (previously `-18:00` through `+18:00`); at hour 14,
  only minute 00 is valid. Real-world offsets span `-12:00` through `+14:00`,
  and `±14:00` is the narrowest range every target's native carrier accepts
  (.NET `DateTimeOffset` caps there), so the authored offset always round-trips.
  Deserialization and serialization reject wider offsets in every target.
- Go, Python, TypeScript, and .NET WIT generation now require `--support-package`
  (Java and JSON Schema generation are unchanged). Support code is imported
  from that caller-owned package instead of copied from `--support-file` or
  `@nexus.support`; support-namespace directives are removed. `@nexus.source`
  now names a helper call relative to the configured support package. Nexgen
  prefixes that call and imports support for every sourced field. The
  per-language `<lang>-support-import` options are removed.
  `@nexus.output-transform` remains an authored expression.
- .NET generic type parameters now use the C# `T` prefix. For example, the
  authored `output-t` alias generates `TOutput` instead of `OutputT`.

### Fixed

- Operation-free WIT interfaces now honor `@nexus.namespace`, and .NET names
  their namespace after the interface (`Nexgen.<InterfaceName>`) instead of
  falling back to `Nexgen.Generated`.

## [0.2.7] - 2026-10-01

### Changed

- Operation-free WIT interfaces now generate their public models without an
  empty service definition or client.
- Generated Python protobuf model converters now encode and decode oneof
  variants with `match` statements over the typed field and the protobuf
  `WhichOneof` case, and trust their static types. Serializing a value that is
  not one of the declared variants, or decoding a oneof case unknown to the
  generated model, no longer raises a dedicated `ValueError`/`TypeError`.

## [0.2.6] - 2026-09-17

### Added

- Experimental TypeScript System Nexus generation now emits operation-specific
  Workflow outbound interceptor contracts and serialization-context registry metadata.

## [0.2.5] - 2026-09-08

### Added

- .NET System Nexus bindings now generate operation-specific workflow outbound
  interceptor points when invoked with `--system-nexus --native-api`.
- JSON Schema file roots and `$defs` entries that consist solely of a `$ref`
  now generate aliases for the referenced model in Go, TypeScript, and Python;
  Java resolves every alias use directly to the target class. Aliases work
  across files and in operation input/output positions without emitting an
  empty placeholder model.

### Changed

- Generated JSON Schema TypeScript packages now require Temporal SDK 1.23.0 or
  newer and nexus-rpc 0.0.3 or newer. They use the SDK's
  `createPayloadValidationError` factory, and the SDK automatically applies
  their operation transfer type converters at Nexus payload boundaries. Models
  import the `TransferTypeConverter` contract directly from `nexus-rpc`.
- JSON and YAML schema loading no longer performs a separate lossless numeric
  lexeme preflight. Fractional `const`, `default`, or `enum` literals that round
  to integral binary64 values may therefore be accepted in `integer` positions;
  the JSON Schema `type` specification documents this load-time limitation.
- JSON Schema load errors now retain schema-position breadcrumbs and actionable
  remedies for malformed or unresolved `$ref` pointers, unsupported boolean
  subschemas, empty member names, and duplicate scalar `oneOf` branches.
- JSON Schema reference discovery now ignores `$ref`-shaped annotation data,
  rejects `$defs` outside model positions and references outside the invocation
  root, and keeps `$comment`, `examples`, and `deprecated` siblings as inert
  member annotations instead of materializing a new type.
- JSON Schema object-count satisfiability checks now reject a
  `minProperties` floor above a finite `propertyNames` key space and a
  `maxProperties` cap below the union of always-required keys and a
  `dependentRequired` closure. Generated Java count comparisons also suffix
  bounds above the 32-bit literal range with `L`.

### Breaking Changes

- Materialized JSON Schema `time` and `date-time` offsets are now limited
  uniformly to `-18:00` through `+18:00`; at hour 18, only minute 00 is valid.
  Java `date-time` fields use the idiomatic `OffsetDateTime` type.
  Deserialization and serialization enforce the same offset domain in every
  target.
- JSON Schema TypeScript generation now rejects two default-bearing members
  that would both export the same stable `DEFAULT_<FIELD>` constant, including
  declarations in different input files. The generator no longer changes an
  existing constant to `DEFAULT_<MODEL>_<FIELD>` when another model is added;
  use `x-ts-name` on one declaring member to disambiguate without changing its
  JSON wire key.

### Fixed

- JSON Schema emitted-name planning now covers Go and Java compiled-regex
  identifiers and Java inline-union nested types. Member overrides move these
  derived names, and collisions reject before generation. TypeScript, Python,
  and Java generated-file path conflicts now report both claimants and a
  working rename remedy; Go reports the same detail when a single-input
  output's derived package identifier would overwrite `definitions.go`.
  TypeScript serializer object guards preserve the model's member types during
  narrowing.
- JSON Schema descriptions now reject source-breaking control characters,
  neutralize Go build/tool directives in generated comments, and escape Java
  backslashes from Unicode-escape preprocessing.
- Python JSON Schema packages now derive imports of models moved into
  `_recursive.py` from planned reference edges. Generated imports no longer
  depend on a type name appearing in rendered source text or documentation.
- JSON Schema service-file SDK import collisions now consider only services and
  operation I/O types that actually enter that file. Unrelated models named
  `Operation` or `Service` remain valid, while using them as Python or Java
  operation I/O reports a load-time collision.

## [0.2.4] - 2026-09-02

### Added

- .NET System Nexus bindings now generate operation-specific workflow outbound
  interceptor points when invoked with `--system-nexus --native-api`.

## [0.2.3] - 2026-08-28

### Changed

- `cargo build-examples` now rebuilds both WIT and JSON Schema samples by
  default. Use `--format wit` or `--format json-schema` for focused generation;
  the separate `cargo build-json-examples` command has been removed.
- .NET WIT models now generate as immutable records with init-only properties.
  Generated callers explicitly provide values supplied by `@nexus.source`;
  wire deserialization retains the value carried by the request.

### Breaking Changes

- Protobuf-backed native WIT variants must now bind directly to their oneof with
  `@nexus.proto "<message>.<oneof>"`. A message-only `@nexus.proto` directive
  remains valid for records, enums, and flags.

## [0.2.2] - 2026-08-25

### Added
- `@nexus.type` now reports an explicit error when combined with `@nexus.proto`
  on a native WIT record, variant, enum, or flags declaration.

- WIT signal-with-start request models now carry Temporal headers while keeping
  them out of generated convenience operation APIs.
- .NET proto-backed models now use Temporal SDK transfer-type converters. The
  generated output requires `Temporalio` 1.18.0 or newer; generic proto-backed
  .NET models report an explicit unsupported-conversion error until the SDK
  supports generic converter registration.
- JSON Schema validation now raises a non-retryable Temporal application
  failure with type `PayloadValidationError` and the aggregated `Violation`
  list as its first detail in Go, TypeScript, Python, and Java. Python output
  now requires Temporal SDK 1.32.0 or newer and calls
  `temporalio.converter.create_payload_validation_error`; generated
  compatibility helpers remain for Go and TypeScript until their factories are
  available in supported releases, while Java inlines the SDK call with the
  corresponding TODO. Python packages continue to export
  `Violation` from their root `__init__.py`.
- Python JSON Schema packages now export `ValidationError` and `Violation`
  from their root `__init__.py`; callers no longer need to import the private
  `_definitions` module.
- Python WIT variants now generate one tagged slotted dataclass per case and a
  union alias over those classes. Generated constructors assign non-init
  literal tag fields. Direct JSON payloads use adjacent-tagged objects, and
  concrete records and resources that contain variants register transfer type
  converters with Temporal's default data converter. Private functions own the
  nested variant dispatch. Protobuf `oneof` converters construct and match the
  same public case classes without using the JSON representation.
- Added grouped protobuf `oneof` authoring and bidirectional Python conversion,
  including required and optional oneofs, scaffolding through `add-rpc` and
  `add-message`, generated Python case dataclasses for the backing WIT variants,
  and explicit diagnostics for unsupported target backends.
- Python proto-backed generic records may use Temporal `Payload` and `Payloads`
  fields (including oneof members) as runtime value carriers. Decoding preserves
  concrete runtime type arguments through nested models and `Payload` values.
- JSON Schema: An object `oneOf` branch may now be written **inline**, whatever
  its shape. A structured branch (declared `properties`, or a typed
  `additionalProperties`) is named — `<Union>Object` for a lone branch, or the
  branch's own `x-<lang>-name` — and emitted as the same named model an authored
  `$defs` definition of that shape produces, so it validates, exports, and
  round-trips identically in all four languages. Two or more inline object
  branches must each carry the target's `x-<lang>-name`: every branch would
  otherwise derive the same name, and a discriminator `const` is a wire value,
  not an identifier.
- JSON Schema: A `oneOf` sum type may now be written in an **element
  position** — an array's `items` (at any depth) or an object's typed
  `additionalProperties`. It is named after its position (`<Enclosing>Item` /
  `<Enclosing>Value`, or its own `x-<lang>-name`), moved into `$defs`, and the
  position rewritten to a `$ref`, so the element type is an ordinary named union
  in all four languages — including any inline object branch it carries, which is
  named in turn. Previously such a union was silently collapsed to one branch
  (Go, Java) or distributed over the array (TypeScript).
- JSON Schema: The free-form object (`type: object` with
  `additionalProperties: true` and no `properties`) is now supported as a `oneOf`
  branch. Its members are carried verbatim in every language: Go and Java
  synthesize the wrapper the union needs (`<Union>Object`), TypeScript and Python
  inline it as `Record<string, unknown>` / `dict[str, Any]`.

### Changed

- JSON Schema conformance is now enforced end to end: the loader rejects unknown
  schema and Nexus-envelope members (including `endpoint` and OpenAPI
  `discriminator`), discovers transitive local `$ref` files and nested RFC 6901
  `$defs` pointers, and normalizes `allOf` annotations and constraints before
  generation. Generated Go, TypeScript, Python, and Java APIs now keep mixed
  declared/typed catch-all objects fully typed, apply complete `contains` and
  `propertyNames` scalar matchers in both directions, enforce wire-string
  constraints around temporal/byte materialization, keep closed/default values
  native, and mark deprecated types, fields, services, and operations
  idiomatically. Generated documentation also preserves paragraphs, wraps at 88
  columns, and escapes target comment syntax. These changes add no CLI flags and
  do not change the JSON wire format.

- JSON Schema numbers round-trip by mathematical JSON value rather than token
  spelling: whitespace, object-member order, and spellings such as `5`, `5.0`,
  and `5e0` are not identity-bearing. Generated Java keeps idiomatic `double`
  serialization rather than applying a Java-only spelling normalization.

- Generated source headers now include the version of the `nexgen` binary that
  produced them.
- Go: Changed godoc formatting to better match Temporal SDKs.
- Protobuf-backed models now consistently generate conversions in both
  directions whenever they are reachable. Go and TypeScript emit previously
  suppressed complementary helpers, operation-free exported models receive the
  same validation as operation-used models, and Java now reports its existing
  lack of protobuf model support instead of silently dropping protobuf
  operation types.
- JSON Schema: An `x-<lang>-name` alongside a `$ref` is no longer merged as an
  implicit-`allOf` conjunct, which cloned the referenced target into the use site.
  It names the _member_ the reference is bound to and leaves the reference intact
  — the one sibling keyword treated this way, because it asserts nothing about the
  value, and the only way to rename a member whose type is a `$ref` (a member
  named `class` was otherwise unfixable in Python and Java).
- TypeScript: JSON Schema models now export `TransferTypeConverter` instances
  (`fromTransferType`/`toTransferType`) instead of mapper classes, and generated
  operations reference them through `inputType`/`outputType`. Converter names
  follow resolved model names, participate in collision checks, and require the
  nexus-rpc type-info API.
- Generating into an existing `--output` directory no longer deletes it first.
  The directory is written into instead, so pre-existing files and
  subdirectories are preserved; generated files are still overwritten in place.
  A file left over from an earlier run whose definition has since been renamed
  or removed now stays behind until it is deleted. The `build-examples` and
  `build-json-examples` maintenance commands, which own the directories they
  write, delete each example's output directory before regenerating it, so the
  checked-in samples stay free of stale files.
- Java: A `oneOf` union now carries its `JsonNode` dispatcher as a static
  `fromNode` on the union interface in **both** positions — a named `$defs` union
  and a union written inline on a property (whose interface is nested in the
  declaring class). The enclosing deserializer reads the member with one
  delegating call instead of an inlined token chain, and a union member
  serializes by runtime class: object branches through their POJO's serializer,
  scalar/array wrappers through Jackson's `@JsonValue` on `getValue()`.
- JSON Schema: A **materializing** keyword on a non-object branch of a `oneOf`
  sum type — a temporal `format` (`date-time`/`date`/`time`/`duration`) or a
  `contentEncoding` — is now **rejected at load** with a located diagnostic. The
  synthesized `<Union><Kind>` wrapper has no native construct to hold, so the
  branch materialized in Python while Go, TypeScript, and Java carried an
  unvalidated `string`. The remedy is a plain `string` branch (still fully
  validated) or an object branch carrying the value as a property, where
  materialization already works. Asserted string formats (`uuid`, `email`,
  `hostname`, `uri`, `ipv4`, `ipv6`) are unaffected, and the nullability
  `oneOf:[{T},{null}]` is not a sum type, so a materialized nullable field keeps
  working.

### Breaking Changes

- JSON Schema: generated value-constant names have changed. Java `const` and
  `enum` constants now derive from the value instead of the member name, and Go
  and Java give mathematically equal numeric spellings the same constant name.
  Explicit `x-<lang>-const-name` and `x-<lang>-enum-names` overrides are unchanged.
- JSON Schema (Python): `number` values are now stored and emitted as binary64
  `float`s. Large integers may lose precision and integral values may serialize
  with a `.0` suffix; `integer` values remain Python `int`s.
- JSON Schema: `pattern` now rejects expressions that are not portable across
  all target regex engines or that permit exponential backtracking. Portable
  expressions are normalized where necessary so their behavior agrees.
- JSON Schema: `contentEncoding` now rejects non-canonical encodings instead of
  decoding them to bytes that serialize to a different wire value.
- JSON Schema: unsupported or ambiguous schemas that previously produced wrong
  or uncompilable output now reject at load. This includes materializing temporal
  formats in `propertyNames` or `contains`, defaults on sum-type `oneOf`s,
  invalid or colliding emitted names, mathematically duplicate enum values,
  shapeless union branches, invalid `propertyNames` applicators, impossible
  numeric ranges, and non-string schema documentation.

- Python: JSON Schema output now uses slotted, keyword-only dataclasses instead
  of Pydantic and works with the default Temporal converter, removing the
  Pydantic dependency and contrib converter wiring. Generated transfer converters
  preserve wire names, carry unknown fields in `additional_properties` instead of
  `model_extra`, aggregate structured validation errors, collapse absent and
  explicit-null optional-and-nullable values to `None`, and surface schema
  defaults through mutable properties whose deleter restores unset state.
- Python WIT variant values now use generated case objects instead of tagged
  tuples. Existing callers must construct and match the exported case classes.
  WIT `result<T, E>` and JSON Schema `oneOf` behavior are unchanged.
- Python variants that back protobuf `oneof` fields now use generated case
  dataclasses instead of tagged tuples. Python variants outside protobuf-backed
  models retain their tagged tuple representation.
- Go: The word "id" is now capitalized as "ID" instead of "Id".
- Java: A map-shaped model (a pure typed map — `additionalProperties` with no
  declared `properties`) now names its catch-all member `additionalProperties`,
  matching the struct-shaped POJOs and the other languages (Go
  `AdditionalProperties`, TypeScript `additionalProperties`) as
  `additionalProperties.md` specifies. The generated accessor is
  `getAdditionalProperties()` (was `getValues()`); the constructor keeps its
  single positional map parameter, so only getter call sites need updating. The
  wire form is unchanged.
- Renamed the project to `nexgen`. The crate is published as `nexgen` (was
  `nex-gen`), generated .NET code uses the `Nexgen.*` namespaces and the
  `NexgenClient`/`RequireNexgenClient` members (were `NexGen.*` and
  `NexGenClient`/`RequireNexGenClient`), the TypeScript definitions namespace is
  `__nexgenDefinitions` (was `__nexGenDefinitions`), and the samples honor
  `NEXGEN_BIN` (was `NEX_GEN_BIN`). Generated-file headers and the
  `[GeneratedCode]` attribute now read `nexgen`.

### Fixed

- Python proto-backed models now consistently register their Temporal transfer
  type converters after the model and converter definitions. Generic models
  preserve static type information without casting class decorators to `Any`.
- JSON Schema: Go and Java now enforce constraints from nullable schemas, and
  Java supports nested nullable array elements. Recursive `allOf` merges no
  longer discard `$ref` or `oneOf` children.
- JSON Schema: cross-file union branches now resolve in Go, TypeScript, and
  Python. Go also preserves services from modules that declare no local models.
- JSON Schema: numeric validation is consistent across targets. Go rejects
  quoted numbers and uses the shared floating-point `multipleOf` semantics; all
  targets enforce the safe-integer limit and accept integral count bounds such
  as `minItems: 2.0`.
- JSON Schema: discriminated unions, `uniqueItems`, `contains`, and `const`/`enum`
  constraints now evaluate canonical JSON values consistently across targets.
  Numeric and boolean `x-<lang>-enum-names` overrides also work in Go and Java.
- JSON Schema: temporal and binary values now validate and round-trip
  consistently. Over-precision fractional seconds are truncated, Go and Java
  validate temporal values before serialization, and Java supports temporal and
  binary collections with a stock `ObjectMapper`.
- JSON Schema: generated output now compiles or imports for closed and optional
  `const` objects in TypeScript, quoted documentation and deprecated operations
  in Python, binary/temporal collections and cross-module unions in Go, and
  typed-map union branches in Java.
- JSON Schema (Java): nested serialization violations now carry the correct
  path, `byte[]` members use value semantics, and member Javadoc is emitted on
  getters.

- Java now rejects numeric JSON tokens outside the finite binary64 domain (for
  example `1e400`) with an aggregated, fully pathed violation in ordinary
  properties, union branches, nested arrays, and typed-map members.
- JSON Schema `minItems`, `maxItems`, `uniqueItems`, and `contains` now inspect
  the original wire array in every target even when one or more elements fail
  `items`. Failed conversions no longer fabricate count or duplicate results;
  indexed violations precede sibling array-keyword violations at every depth.

- JSON Schema converters now apply scalar, reference, union, nested-array,
  temporal, and content-encoding handling recursively inside array elements and
  typed-map members. Go reports indexed/keyed violations instead of collapsing
  them to the collection, TypeScript no longer passes a `oneOf` array branch
  through verbatim, and required temporal/base64 runtime support is discovered
  at every nesting depth.
- JSON Schema `number` values now reject `NaN` and positive/negative infinity
  with aggregated, fully pathed validation errors before serialization in every
  target. Go also accepts every valid integer-valued JSON number spelling
  (`1`, `1.0`, `1e2`, `1.5e1`) while continuing to reject fractional and
  over-cap values.
- JSON Schema temporal dates and date-times now use `0001` as their shared
  minimum year. Year `0000` is rejected by schema-literal validation and by the
  generated Go, TypeScript, Python, and Java runtime predicates.
- JSON Schema: Cross-input emission and naming now follow each target's actual
  scope and `x-<lang>-name` overrides. Foreign types are imported rather than
  duplicated, empty TypeScript model modules are omitted, member-derived names
  stay aligned, and root/`$defs`/synthesized collisions fail at load time.
- TypeScript: String array elements now enforce their own constraints and report
  type errors at the indexed element path.
- Python: Closed-value checks now use tuple membership, array-element errors name
  the expected type, converter locals cannot be shadowed by properties, and all
  synthesized module names participate in collision checks. `_definitions` is
  reserved for the generated runtime module.
- JSON Schema: A **non-object `oneOf` branch's own constraints** were dropped in
  three of four languages: only Go carried them, in the synthesized
  `<Union><Kind>` variant's `Validate`. TypeScript cast the narrowed value
  through unchecked, Python emitted a bare `str | SpecInt` with no constraint
  metadata, and Java's wrapper classes held the value without validating it. A
  branch is now held to everything it declares — string lengths, `pattern`, an
  asserted `format`, numeric bounds and `multipleOf`, `minItems`/`maxItems`/
  `uniqueItems`/`contains`, a `const`/`enum` value set — in all four languages and
  both directions, under the union's own violation path. Go additionally dropped a
  branch's `pattern`/`format` while emitting an (empty) `Validate` for it.
- TypeScript: A `const`/`enum` on a non-object `oneOf` branch generated code that
  **did not compile** (`tsc` TS2322): the branch narrowed the member type to its
  literal set while the parse path assigned the wider primitive into it. The
  branch's member type and its narrowed assignment now agree.
- TypeScript: A nested violation carrying no path of its own — a union branch's
  own constraint, an element-level check — was reported with a dangling separator
  (`segments[0].`). The prefix is now the whole path, matching Go and Java.
- JSON Schema: `uniqueItems` and `contains` were dropped on an array-typed **typed
  map member** in Python. Both now run in the member's converter through the
  runtime's `_check_unique_items` / `_check_contains`, with the same reasons the
  property position emits (and the same mechanism now serves a `oneOf` branch).
- JSON Schema: A typed map's members were validated against their type *token*
  only, so every constraint the member type declared was silently dropped — a
  string's `minLength`/`maxLength`/`pattern`/`format`, a number's bounds and
  `multipleOf`, an array's `minItems`/`uniqueItems`/`contains`, a `const`/`enum`
  value set. Every member is now held to everything its type declares, in both
  directions, with the member's key as the violation path. Python additionally
  validated only that a member was a _string_, leaving an object, union, or
  numeric member unchecked and unmaterialized; members now validate and
  materialize through the member type's own converter, so
  `additional_properties` holds the declared type (an `Inner`, an `int` parsed
  from `1.0`, a `datetime`, `bytes`) and re-encodes through it on the way out.
  TypeScript checked members on the way in but not on the way out, and dropped
  a nullable value's constraints in both positions (a member's *and* a
  declared field's).
- JSON Schema: A **nullable** typed-map member (`additionalProperties` as the
  nullability `oneOf`) was mishandled: Go typed the member `T` and dropped a
  `null` member from the map entirely, and Java rejected it. A null member is now
  kept as a null member — Go `map[string]*T`, Java `Map<String, @Nullable T>` —
  matching TypeScript's `Record<string, T | null>` and Python's `T | None`.
- Java: A **nested array** (`items` inside `items`) and an **array-valued typed
  map member** both bound to the placeholder violation `"unsupported nested
array"` at runtime, though `items.md` accepts them. Both now decode elementwise,
  one loop per level, with each level's index in the violation path
  (`grid[1][0]`).
- Java: A materialized temporal `format` or `contentEncoding` in an array element
  or a typed map member emitted `var` for the parsed value, which does not compile
  at the Java 8 baseline the generated code targets.
- TypeScript: A nested array's element loop reused the enclosing loop's variable
  names, so it emitted `item!.push(item)` — which does not compile — and reported
  the inner index twice in the violation path. Each level now carries its own
  element, index, and item bindings.
- TypeScript: A `pattern` or `format` on anything but a declared property — a
  typed map's member, an array element, a key-shape subschema — emitted a check
  referencing an undeclared `PATTERN_…` const, throwing `ReferenceError` at
  validation time. Every string position's regex is now declared.
- JSON Schema: An object written **inline** in a value position — a property, an
  array element at any depth, a typed `additionalProperties` member — had its
  declared shape silently discarded. Go, TypeScript, and Python typed the member
  as an opaque map (`map[string]json.RawMessage` / `Record<string, unknown>` /
  `dict[str, Any]`) and Java as `String`, so declared properties and member
  constraints never reached the generated code; Go additionally never decoded the
  member at all, leaving the value neither typed nor preserved in the catch-all.
  Every inline object is now named after its position (`<Model><Property>`,
  `<Enclosing>Item`, `<Enclosing>Value`), moved into `$defs`, and the position
  rewritten to a `$ref`, so it emits as the ordinary named model the
  `$defs` + `$ref` form produces — materialized, validated, exported, and
  round-tripped identically in all four languages. Nullability no longer changes
  the name: the object inside a `oneOf: [{object}, {"type":"null"}]` wrapper takes
  the position's name too. This covers every object shape, including a typed map
  and the free-form object, whose member-count and key-shape constraints were
  dropped along with the rest.
- JSON Schema: A union-typed array element or map member decoded through the
  whole-collection path, which cannot allocate a sealed interface: Go failed at
  runtime on `[]Union` / `map[string]Union` (`json.Unmarshal` into an interface)
  and Java on `List<Union>` / `Map<String, Union>`
  (`readTreeAsValue(node, Union.class)` on an abstract type). Each element/member
  is now routed through the union's own dispatcher, with its index or key in the
  violation path (`shapes[1]`, `choices.primary`), and the serialize side re-runs
  each element's branch constraints (P12).
- JSON Schema: A **nullable** array element (`items: {oneOf: [{T}, {null}]}`) was
  mishandled in every language: Go typed it `[]T` and silently decoded a wire
  `null` to `T`'s zero value, TypeScript emitted `T | null[]` (an unparenthesized
  union under `[]` — "a T or an array of nulls"), Python dropped the _field's_
  own `| None` because the element annotation already contained one, and Java
  rejected a null element outright. All four now follow `items.md`: `[]*T`,
  `(T | null)[]`, `list[T | None]`, `List<@Nullable T>`.
- TypeScript: An array of models or unions serialized its elements verbatim, so
  an element's in-memory `additionalProperties` bag reached the wire as a literal
  member (and an element's temporal/bytes members were never re-encoded). Each
  element now re-serializes through its own converter, as does a typed map's
  member.
- Go: A schema `description` ending a sentence with a package-like word ("one at
  a time.") added that package to the import block, and an unused import is a Go
  compile error. Package use is now read off the emitted code, not the doc
  comments.
- JSON Schema: A `oneOf` with an inline object branch generated uncompilable Go
  (a marker method on an undeclared `<Union>Object` type) and uncompilable
  TypeScript (a converter named after the anonymous `Record<string, unknown>`
  branch type); Java bound the branch to `null` without a violation.
- Java: An object branch of a union written inline on a property was silently
  dropped — the branch's class implemented nothing, and the parse arm for the
  object token was empty. The branch class now implements the nested union
  interface (`implements <DeclaringClass>.<Union>`) and parses through it.
- Java: A named `oneOf` union def with a scalar, array, or free-form-object
  branch generated uncompilable code — its `fromNode` referenced wrapper classes
  (`<Union>String`, `<Union>Array`, `<Union>Object`) that were never declared.
  The wrappers are now declared inside the union interface.
- Java: An array branch of a `oneOf` union parsed to `null` without a violation;
  its items are now parsed and validated elementwise.
- JSON Schema: A free-form object _definition_ generated an empty Go struct that
  rejected every member as an unknown field, and an empty TypeScript interface
  that dropped every member.
- JSON Schema: A typed map whose members are not strings (for example
  `additionalProperties: {type: integer}`) generated uncompilable Go — a
  `map[string]int64` member decoded as `map[string]string`, with the member
  values never parsed.
- JSON Schema: `minProperties`/`maxProperties`/`propertyNames` on a free-form
  object were dropped in Go, TypeScript, and Python; they are now enforced in
  both directions (P12).
- JSON Schema: TypeScript serialized an object member of a property-level union
  by copying the in-memory value, so the model's `additionalProperties` member
  reached the wire as a literal key and its extras were never spread back out.
  The union now serializes through the branch's converter.
- JSON Schema: TypeScript's serializer for a mixed-kind union returned the lone
  object branch unconditionally, making the scalar/array branches unreachable;
  the object branch is now guarded by the object token, matching the parse side.

## [0.2.1] - 2026-07-31

### Added

- WIT: Added `@nexus.name` directive for customizing generated field names.

## [0.2.0] - 2026-07-28

### Added

- Added the `nexgen` CLI for generating Go, Java, Python, and TypeScript
  bindings from NexusRPC definition files. Types are modeled with JSON Schema
  2020-12: each type becomes a typed model backed by a single shared validator
  that runs on both sides of the wire, so a payload can never be parsed or
  serialized in a shape the contract forbids. Constraint failures aggregate into
  one native error naming every violation, which a Nexus handler maps straight to
  `BAD_REQUEST`. The supported subset is deliberately strict — anything that
  can't be lowered cleanly and identically into all four languages is rejected at
  generation time with a fix-it diagnostic. See the [README](README.md) for the
  supported JSON Schema features, naming overrides, and usage.

### Breaking Changes

- All advanced WIT/proto-oriented functionality now lives behind an `advanced`
  Cargo feature that is off by default, so the published binary offers only the
  documented JSON Schema workflow. This gates the `dotnet` generate target, the
  WIT/proto generate flags (`--support-file`, `--descriptors`, `--format`,
  `--native-api`), and the maintenance subcommands (`build-examples`,
  `build-json-examples`, `add-rpc`, `debug-wit-dir`). Build with
  `cargo build --features advanced` to restore the previous surface.
