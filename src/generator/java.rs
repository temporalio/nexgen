//! Rendering of native language-neutral models and protobuf-backed APIs for Java.
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::PathBuf;

use self::java_string_literal as literal;
use crate::error::{Error, Result};
use crate::generator::json_schema::java as java_json;
use crate::generator::{
    GeneratedFileMap, GeneratedFileOrigin, GeneratedFiles, GeneratedOutputLayout,
};
use crate::nexgen_config::GenerationTarget;
use crate::planning::{
    PlannedFamily, PlannedProtoType, PlannedProtoTypeInfo, PlannedSpec, PlannedType,
    PlannedWireFieldBinding,
};
use crate::spec::*;
use heck::{ToLowerCamelCase, ToShoutySnakeCase, ToUpperCamelCase};
use prost_types::field_descriptor_proto::Type as ProtoType;
use prost_types::{DescriptorProto, FieldDescriptorProto};

pub(crate) mod format;

const DEFAULT_PACKAGE: &str = "generated";
const JAVA_FORMAT_LINE_LENGTH: usize = 88;

fn render_experimental(out: &mut String, indent: &str, experimental: bool) {
    if experimental {
        writeln!(out, "{indent}@io.temporal.common.Experimental").unwrap();
    }
}

pub(crate) fn generate(
    tree: &ApiSpecTree<PlannedFamily>,
    descriptors: &crate::descriptors::DescriptorIndex,
    base_package: Option<&str>,
    support_package: Option<&str>,
) -> Result<GeneratedFiles> {
    let package = base_package.unwrap_or(DEFAULT_PACKAGE);
    if java_json::can_generate(tree, support_package) {
        java_json::generate(tree, package)
    } else {
        generate_api(tree, descriptors, package, support_package.unwrap_or(""))
    }
}

fn package_for_module(base_package: &str, module: &[String]) -> String {
    if module.is_empty() {
        base_package.to_string()
    } else {
        format!("{base_package}.{}", module.join("."))
    }
}

pub(in crate::generator) fn collect_leaves<'a>(
    node: &'a ApiSpecNode<PlannedFamily>,
    leaves: &mut Vec<&'a ApiSpecLeaf<PlannedFamily>>,
) {
    match node {
        ApiSpecNode::Leaf(leaf) => leaves.push(leaf),
        ApiSpecNode::Branch(branch) => {
            for child in branch.children.values() {
                collect_leaves(child, leaves);
            }
        }
    }
}

type Record = RecordSpec<PlannedFamily>;

fn generate_api(
    tree: &ApiSpecTree<PlannedFamily>,
    descriptors: &crate::descriptors::DescriptorIndex,
    package: &str,
    support: &str,
) -> Result<GeneratedFiles> {
    let mut leaves = Vec::new();
    collect_leaves(&tree.root, &mut leaves);
    let mut names = BTreeMap::new();
    for leaf in &leaves {
        if let Some(resource) = leaf
            .spec
            .services
            .iter()
            .flat_map(|service| &service.resources)
            .find(|resource| !resource.data.type_parameters.is_empty())
        {
            return Err(Error::UnsupportedGenericResource {
                language: crate::language::Language::Java,
                resource: resource.name.clone(),
            });
        }
        let pkg = package_for_module(package, &leaf.module_path.0);
        for (key, entry) in &leaf.spec.types {
            let name = match &entry.declaration {
                TypeDeclSpec::Record(v) => &v.name,
                TypeDeclSpec::Enum(v) => &v.name,
                TypeDeclSpec::Flags(v) => &v.name,
                TypeDeclSpec::Variant(v) => &v.name,
                TypeDeclSpec::External(_) => continue,
            };
            names.insert(key.clone(), format!("{pkg}.{}", name.to_upper_camel_case()));
        }
    }
    let mut files = GeneratedFileMap::default();
    let mut parameter_names = BTreeSet::new();
    for leaf in &leaves {
        for entry in leaf.spec.types.values() {
            let parameters = match &entry.declaration {
                TypeDeclSpec::Record(record) => {
                    for field in record.fields.values() {
                        if let Some(name) = field
                            .function
                            .as_ref()
                            .and_then(|f| f.result_type_parameter.as_ref())
                        {
                            parameter_names.insert(name.clone());
                        }
                    }
                    leaf.spec.record_type_parameters(&record.full_name)
                }
                TypeDeclSpec::Variant(variant) => {
                    leaf.spec.variant_type_parameters(&variant.full_name)
                }
                _ => Vec::new(),
            };
            parameter_names.extend(parameters.iter().map(|p| p.parameter.name.clone()));
        }
    }
    let mut used_parameters = BTreeSet::new();
    let parameter_names = parameter_names
        .into_iter()
        .map(|name| {
            let preferred = if name.to_ascii_lowercase().contains("result") {
                "R"
            } else {
                "T"
            };
            let emitted = available_type_parameter(preferred, &mut used_parameters);
            (name, emitted)
        })
        .collect::<BTreeMap<_, _>>();
    let runtime = RefCell::new(RuntimeNeeds::default());
    let variables = Cell::new(0);
    let converter_records = records_using_converter(&leaves);
    for leaf in &leaves {
        let pkg = package_for_module(package, &leaf.module_path.0);
        let mut resolved_spec = leaf.spec.clone();
        for peer in &leaves {
            for (name, entry) in &peer.spec.types {
                resolved_spec
                    .types
                    .entry(name.clone())
                    .or_insert_with(|| entry.clone());
            }
        }
        let ctx = Context {
            spec: &resolved_spec,
            package: &pkg,
            root: package,
            support,
            names: &names,
            runtime_needs: &runtime,
            variables: &variables,
            converter_records: &converter_records,
            converter_used: Cell::new(false),
            descriptors,
            parameter_names: &parameter_names,
        };
        let mut insert = |name: &str, body: String| -> Result<()> {
            let output_package = if name.starts_with("internal/") {
                format!("{pkg}.internal")
            } else {
                pkg.clone()
            };
            files.insert(
                leaf.module_path.to_path_buf().join(format!("{name}.java")),
                format!(
                    "// Generated by nexgen v{}. DO NOT EDIT!\npackage {output_package};\n\n{body}",
                    env!("CARGO_PKG_VERSION")
                ),
                GeneratedFileOrigin::input_module(
                    crate::language::Language::Java,
                    &leaf.source_path,
                ),
            )
        };
        for entry in leaf.spec.types.values() {
            match &entry.declaration {
                TypeDeclSpec::Record(record) => {
                    insert(&record.name.to_upper_camel_case(), ctx.record(record))?
                }
                TypeDeclSpec::Enum(enumeration) => {
                    let values = enumeration
                        .values
                        .iter()
                        .map(|v| {
                            format!(
                                "@com.fasterxml.jackson.annotation.JsonProperty({}) {}({}, {})",
                                literal(&v.wire_name),
                                v.name.to_shouty_snake_case(),
                                v.number,
                                literal(&v.wire_name.to_shouty_snake_case())
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(",\n  ");
                    let n = enumeration.name.to_upper_camel_case();
                    insert(
                        &n,
                        format!(
                            "public enum {n} {{\n  {values};\n  private final int number;\n  private final String wireName;\n  {n}(int number, String wireName) {{ this.number = number; this.wireName = wireName; }}\n  public int getNumber() {{ return number; }}\n  public String getWireName() {{ return wireName; }}\n  public static {n} fromWireName(String name) {{ for ({n} value : values()) if (name.equals(value.wireName) || name.endsWith(\"_\" + value.wireName)) return value; throw new IllegalArgumentException(\"Unknown enum value: \" + name); }}\n  public static {n} fromNumber(int number) {{ for ({n} value : values()) if (value.number == number) return value; throw new IllegalArgumentException(\"Unknown {n} number: \" + number); }}\n}}\n"
                        ),
                    )?;
                }
                TypeDeclSpec::Flags(flags) => {
                    let n = flags.name.to_upper_camel_case();
                    let values = flags
                        .flags
                        .iter()
                        .map(|f| format!("{}(1L << {})", f.name.to_shouty_snake_case(), f.bit))
                        .collect::<Vec<_>>()
                        .join(",\n  ");
                    insert(
                        &n,
                        format!(
                            "public enum {n} {{\n  {values};\n  public final long bit;\n  {n}(long bit) {{ this.bit = bit; }}\n  public long getBit() {{ return bit; }}\n}}\n"
                        ),
                    )?;
                }
                TypeDeclSpec::Variant(variant) => {
                    insert(&variant.name.to_upper_camel_case(), ctx.variant(variant))?
                }
                TypeDeclSpec::External(_) => (),
            }
        }
        for service in &leaf.spec.services {
            let n = service
                .code_name
                .value()
                .unwrap_or(&service.name)
                .to_upper_camel_case();
            let internal_service = crate::nexgen_config::current().system_nexus
                && crate::nexgen_config::current()
                    .targets
                    .contains(&GenerationTarget::Workflow);
            insert(
                &if internal_service {
                    format!("internal/{n}")
                } else {
                    n.clone()
                },
                ctx.service(service, &n),
            )?;
            if crate::nexgen_config::current()
                .targets
                .contains(&GenerationTarget::Workflow)
            {
                insert(&operations_class(service), ctx.operations(service)?)?;
                for operation in &service.operations {
                    if let Some(options) = ctx.operation_options(service, operation)? {
                        insert(&options.0, options.1)?;
                    }
                }
            }
            for resource in &service.resources {
                insert(
                    &resource.data.type_name.to_upper_camel_case(),
                    ctx.resource(service, &resource.data),
                )?;
            }
        }
        if crate::nexgen_config::current().system_nexus
            && crate::nexgen_config::current()
                .targets
                .contains(&GenerationTarget::Workflow)
            && !leaf.spec.services.is_empty()
        {
            insert(
                "SystemNexusWorkflowOutboundInterceptor",
                ctx.interceptors()?,
            )?;
            insert("internal/SystemNexusOperations", ctx.registry())?;
        }
    }
    if crate::nexgen_config::current().system_nexus {
        files.insert(
            PathBuf::from("system-nexus-roots.txt"),
            system_nexus_roots(&leaves)
                .into_iter()
                .map(|root| format!("{root}\n"))
                .collect(),
            GeneratedFileOrigin::fixed("system Nexus operation roots"),
        )?;
    }
    if !runtime.borrow().is_empty() {
        files.insert(
            PathBuf::from("NexgenRuntime.java"),
            format!(
                "// Generated by nexgen. DO NOT EDIT!\npackage {package};\n{}",
                java_runtime(
                    &runtime.borrow(),
                    leaves.iter().any(|leaf| !leaf.module_path.0.is_empty())
                )
            ),
            GeneratedFileOrigin::fixed("Java WIT runtime"),
        )?;
    }
    Ok(GeneratedFiles {
        layout: GeneratedOutputLayout::Directory,
        files: files.into_files(),
        warnings: Vec::new(),
    })
}

struct Context<'a> {
    spec: &'a PlannedSpec,
    package: &'a str,
    root: &'a str,
    support: &'a str,
    names: &'a BTreeMap<String, String>,
    runtime_needs: &'a RefCell<RuntimeNeeds>,
    variables: &'a Cell<usize>,
    /// The proto-backed records whose `toProto` and `fromProto` take a converter parameter.
    converter_records: &'a BTreeSet<String>,
    /// Whether the proto conversion of the record being rendered uses its converter parameter.
    converter_used: Cell<bool>,
    descriptors: &'a crate::descriptors::DescriptorIndex,
    parameter_names: &'a BTreeMap<String, String>,
}

fn context_propagation_error(operation: &str, reason: &str) -> Error {
    Error::InvalidWitDirective {
        path: PathBuf::from("<java-plan>"),
        context: format!("operation `{operation}`"),
        directive: "@nexus.context-propagation".into(),
        reason: reason.into(),
    }
}

/// Returns the protobuf messages that can be the top-level message of a System Nexus envelope.
///
/// The inputs and outputs of the operations are roots. An interface without operations, such as a
/// set of notification models, declares models that callers send as envelopes. In such an
/// interface, each proto-backed record that no other declared type references is also a root.
fn system_nexus_roots(leaves: &[&ApiSpecLeaf<PlannedFamily>]) -> BTreeSet<String> {
    let mut roots = BTreeSet::new();
    let mut referenced = BTreeSet::new();
    for leaf in leaves {
        for entry in leaf.spec.types.values() {
            match &entry.declaration {
                TypeDeclSpec::Record(record) => {
                    for field in record.fields.values() {
                        collect_record_references(&field.field_type, &mut referenced);
                    }
                }
                TypeDeclSpec::Variant(variant) => {
                    for payload in variant
                        .cases
                        .iter()
                        .filter_map(|case| case.payload.as_ref())
                    {
                        collect_record_references(payload, &mut referenced);
                    }
                }
                _ => (),
            }
        }
    }
    for leaf in leaves {
        for service in &leaf.spec.services {
            for operation in &service.operations {
                for ty in [operation.input.as_ref(), operation.output.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    match ty.without_option() {
                        TypeSpec::Record(record) => {
                            if let Some(info) = leaf
                                .spec
                                .record(&record.full_name)
                                .and_then(|r| r.data.proto.as_ref())
                            {
                                roots.insert(info.full_name.clone());
                            }
                        }
                        TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(
                            message,
                        ))) => {
                            roots.insert(message.proto.full_name.clone());
                        }
                        _ => (),
                    }
                }
            }
        }
        if !leaf.spec.services.is_empty() {
            continue;
        }
        for entry in leaf.spec.types.values() {
            if let TypeDeclSpec::Record(record) = &entry.declaration
                && let Some(info) = record.data.proto.as_ref()
                && !referenced.contains(&record.full_name)
            {
                roots.insert(info.full_name.clone());
            }
        }
    }
    roots
}

/// Returns the proto-backed records whose `toProto` or `fromProto` uses a converter.
///
/// A record that holds a nested record uses a converter if the nested record does. Thus the set
/// grows until no record changes. Other records get no converter parameter, so they convert
/// outside a transfer conversion scope.
fn records_using_converter(leaves: &[&ApiSpecLeaf<PlannedFamily>]) -> BTreeSet<String> {
    let variant = |name: &str| leaves.iter().find_map(|leaf| leaf.spec.variant(name));
    let mut records = BTreeSet::new();
    loop {
        let count = records.len();
        for leaf in leaves {
            for (name, record) in leaf.spec.records() {
                if record.data.proto.is_none() || records.contains(name) {
                    continue;
                }
                let uses_converter = record
                    .fields
                    .values()
                    .filter(|f| !f.origin.as_ref().is_some_and(FieldPolicy::is_omitted))
                    .any(|f| match &f.data.wire_binding {
                        Some(PlannedWireFieldBinding::Value { wire_type, .. }) => {
                            conversion_uses_converter(&f.field_type, wire_type, &records)
                        }
                        Some(PlannedWireFieldBinding::VariantMembers { members, .. }) => {
                            let TypeSpec::Variant(v) = f.field_type.without_option() else {
                                return false;
                            };
                            variant(&v.full_name).is_some_and(|variant| {
                                variant.cases.iter().any(|case| {
                                    case.payload.as_ref().is_some_and(|ty| {
                                        members.iter().any(|m| {
                                            m.wire_name == case.wire_name
                                                && conversion_uses_converter(
                                                    ty,
                                                    &m.wire_type,
                                                    &records,
                                                )
                                        })
                                    })
                                })
                            })
                        }
                        None => false,
                    });
                if uses_converter {
                    records.insert(name.to_string());
                }
            }
        }
        if records.len() == count {
            return records;
        }
    }
}

/// Returns whether `Context::to_wire` or `Context::from_wire` uses the converter for a value of
/// type `ty` on the `wire` type. `records` holds the nested records that take a converter.
fn conversion_uses_converter(
    ty: &PlannedType,
    wire: &PlannedType,
    records: &BTreeSet<String>,
) -> bool {
    match ty.without_option() {
        TypeSpec::Record(r) => records.contains(&r.full_name),
        TypeSpec::Enum(_) | TypeSpec::Flags(_) | TypeSpec::Bytes => false,
        TypeSpec::List(inner) => match wire.without_option() {
            TypeSpec::List(w) => conversion_uses_converter(inner, w, records),
            // The list is a payload carrier.
            _ => true,
        },
        TypeSpec::Map(k, v) => match wire.without_option() {
            TypeSpec::Map(wk, wv) => {
                conversion_uses_converter(k, wk, records)
                    || conversion_uses_converter(v, wv, records)
            }
            // The map is a payload carrier.
            _ => true,
        },
        TypeSpec::TypeParameter(_) => true,
        TypeSpec::External(ExternalTypeSpec::Alias(a)) if a.type_name.value().is_none() => {
            conversion_uses_converter(&a.target, wire, records)
        }
        TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) => {
            m.replacement.is_some()
                || m.proto.full_name.ends_with(".Payload")
                || m.proto.full_name.ends_with(".Payloads")
        }
        TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Enum(_))) => false,
        _ => matches!(
            wire.without_option(),
            TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m)))
                if m.replacement.is_some()
        ),
    }
}

/// Adds the full name of each record that `ty` contains to `referenced`.
fn collect_record_references(ty: &TypeSpec<PlannedFamily>, referenced: &mut BTreeSet<String>) {
    match ty {
        TypeSpec::Option(inner) | TypeSpec::List(inner) => {
            collect_record_references(inner, referenced)
        }
        TypeSpec::Tuple(items) => {
            for item in items {
                collect_record_references(item, referenced);
            }
        }
        TypeSpec::Map(key, value) => {
            collect_record_references(key, referenced);
            collect_record_references(value, referenced);
        }
        TypeSpec::Result { ok, err } => {
            for inner in [ok, err].into_iter().flatten() {
                collect_record_references(inner, referenced);
            }
        }
        TypeSpec::Record(record) => {
            referenced.insert(record.full_name.clone());
        }
        TypeSpec::External(ExternalTypeSpec::Alias(alias)) => {
            collect_record_references(&alias.target, referenced)
        }
        _ => (),
    }
}

fn available_type_parameter(preferred: &str, used: &mut BTreeSet<String>) -> String {
    std::iter::once(preferred.to_string())
        .chain("TUVWXYZABCDEFGHIJKLMNOPQRS".chars().map(|c| c.to_string()))
        .chain((1..).map(|i| format!("T{i}")))
        .find(|name| used.insert(name.clone()))
        .unwrap()
}

#[cfg(test)]
mod type_parameter_tests {
    use super::*;

    #[test]
    fn allocates_distinct_conventional_names_before_indexed_fallback() {
        let mut used = BTreeSet::new();
        assert_eq!(available_type_parameter("R", &mut used), "R");
        for _ in 1..26 {
            let name = available_type_parameter("R", &mut used);
            assert_eq!(name.len(), 1);
            assert!(name.as_bytes()[0].is_ascii_uppercase());
        }
        assert_eq!(used.len(), 26);
        assert_eq!(available_type_parameter("R", &mut used), "T1");
    }
}

#[cfg(test)]
mod system_nexus_root_tests {
    use super::*;
    use crate::descriptors::DescriptorIndex;
    use crate::language::Language;

    /// Plans an authored input in System Nexus mode and passes its leaves to `f`.
    fn with_leaves<T>(input: &str, f: impl FnOnce(&[&ApiSpecLeaf<PlannedFamily>]) -> T) -> T {
        let _config = crate::nexgen_config::scope(crate::nexgen_config::NexgenConfig {
            system_nexus: true,
            ..Default::default()
        });
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let spec = crate::parser::load_api_spec_from_wit_for_language_with_inputs(
            Language::Java,
            &[root.join(input), root.join("advanced/samples/inputs/deps")],
        )
        .unwrap();
        let descriptors =
            DescriptorIndex::load(&root.join("advanced/samples/descriptors/temporal_api.bin"))
                .unwrap();
        let tree =
            crate::plan_tree(Language::Java, ApiSpecTree::single(spec), &descriptors).unwrap();
        let mut leaves = Vec::new();
        collect_leaves(&tree.root, &mut leaves);
        f(&leaves)
    }

    /// Plans a sample input in System Nexus mode and returns its roots.
    fn roots(input: &str) -> Vec<String> {
        with_leaves(input, |leaves| {
            system_nexus_roots(leaves).into_iter().collect()
        })
    }

    #[test]
    fn top_level_models_of_an_interface_without_operations_are_roots() {
        assert_eq!(
            roots("advanced/sdk/notification-service.wit"),
            [
                "temporal.api.notificationservice.v1.OnCompleteRequest",
                "temporal.api.notificationservice.v1.OnCompleteResponse",
            ]
        );
    }

    /// Plans a sample input and returns the proto messages of the records that take a converter.
    fn converter_messages(input: &str) -> Vec<String> {
        with_leaves(input, |leaves| {
            let records = records_using_converter(leaves);
            leaves
                .iter()
                .flat_map(|leaf| leaf.spec.records())
                .filter(|(name, _)| records.contains(*name))
                .filter_map(|(_, record)| record.data.proto.as_ref())
                .map(|info| info.full_name.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        })
    }

    #[test]
    fn a_model_without_a_payload_field_takes_no_converter() {
        assert_eq!(
            converter_messages("advanced/sdk/notification-service.wit"),
            ["temporal.api.notificationservice.v1.OnCompleteRequest"]
        );
    }

    #[test]
    fn a_model_takes_a_converter_if_a_nested_model_does() {
        // CancelWorkflowRequest holds only a WorkflowExecution, which has no payload field.
        assert_eq!(
            converter_messages("advanced/samples/inputs/start-workflow.wit"),
            ["temporal.api.workflowservice.v1.StartWorkflowExecutionRequest"]
        );
        // ComputeConfigScalingGroup has no payload field, but it holds models that do.
        assert!(
            converter_messages("advanced/samples/inputs/proto-generic.wit")
                .contains(&"temporal.api.compute.v1.ComputeConfigScalingGroup".to_string())
        );
    }

    #[test]
    fn a_model_that_another_model_references_is_not_a_root() {
        // PauseActivityRequest references WorkflowExecution.
        assert_eq!(
            roots("advanced/samples/inputs/proto-oneof.wit"),
            [
                "temporal.api.update.v1.Outcome",
                "temporal.api.workflowservice.v1.PauseActivityRequest",
            ]
        );
    }
}

fn ident(name: &str) -> String {
    let n = name.to_lower_camel_case();
    match n.as_str() {
        "class" | "interface" | "enum" | "default" | "public" | "private" | "protected"
        | "static" | "final" | "void" | "new" | "return" | "switch" | "case" | "instanceof"
        | "this" | "super" | "throw" | "throws" | "try" | "catch" | "finally" | "package"
        | "import" | "extends" | "implements" | "native" | "synchronized" | "volatile"
        | "transient" | "abstract" | "assert" | "boolean" | "byte" | "char" | "short" | "int"
        | "long" | "float" | "double" | "const" | "goto" | "if" | "else" | "while" | "do"
        | "for" | "break" | "continue" | "true" | "false" | "null" => format!("{n}_"),
        _ => n,
    }
}

fn operations_class(service: &ServiceSpec<PlannedFamily>) -> String {
    service
        .operations_class
        .value()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            format!(
                "{}Operations",
                service
                    .code_name
                    .value()
                    .unwrap_or(&service.name)
                    .to_upper_camel_case()
            )
        })
}

fn proto_name(info: &PlannedProtoTypeInfo) -> String {
    if let Some(reference) = info.reference.value().filter(|r| *r != info.full_name) {
        return reference.to_string();
    }
    let relative = crate::planning::relative_descriptor_name(&info.full_name, &info.package);
    let options = info.file_options.as_ref();
    let package = options
        .and_then(|o| o.java_package.as_deref())
        .unwrap_or(&info.package);
    if options.is_some_and(|o| o.java_multiple_files.unwrap_or(false)) {
        return format!("{package}.{relative}");
    }
    let outer = options
        .and_then(|o| o.java_outer_classname.clone())
        .unwrap_or_else(|| {
            info.file_name
                .as_deref()
                .unwrap_or("message.proto")
                .rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".proto")
                .to_upper_camel_case()
        });
    format!("{package}.{outer}.{relative}")
}

#[derive(Clone, Copy)]
struct WireField<'a> {
    field: &'a FieldDescriptorProto,
    message: &'a DescriptorProto,
}

/// The Temporal message that carries the value of a type parameter on the wire.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PayloadCarrier {
    Payload,
    Payloads,
}

/// Returns the carrier when the wire sends a type parameter in a `Payload` or `Payloads`
/// message.
fn payload_carrier(ty: &PlannedType, wire: &PlannedType) -> Option<PayloadCarrier> {
    if !matches!(ty.without_option(), TypeSpec::TypeParameter(_)) {
        return None;
    }
    match wire.without_option() {
        TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) => {
            match m.proto.full_name.as_str() {
                "temporal.api.common.v1.Payload" => Some(PayloadCarrier::Payload),
                "temporal.api.common.v1.Payloads" => Some(PayloadCarrier::Payloads),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Returns true when the wire value must be present, because the field is not an `option`.
fn required_on_wire(field: &RecordFieldSpec<PlannedFamily>) -> bool {
    field.required && !matches!(field.field_type, TypeSpec::Option(_))
}

fn missing_required_field(exception: &str, description: &str) -> String {
    format!(
        "throw new {exception}({});",
        literal(&format!("missing required field {description}"))
    )
}

/// Renders a statement that rejects a `Payloads` carrier with more than one payload. Like the
/// SDK, the decode accepts zero payloads as the default value.
fn payload_count_check(indent: &str, payloads: &str, description: &str) -> String {
    format!(
        "{indent}if ({payloads}.getPayloadsCount() > 1) throw new IllegalArgumentException({} + {payloads}.getPayloadsCount());\n",
        literal(&format!(
            "expected at most one payload in {description}, found "
        ))
    )
}

// Match protoc's Java naming, including digit boundaries, reserved inherited
// methods, and repeated-field Count/List accessor collisions.
fn proto_field_name(field: &FieldDescriptorProto) -> String {
    let name = if field.r#type == Some(ProtoType::Group as i32) {
        field
            .type_name
            .as_deref()
            .unwrap_or_default()
            .rsplit('.')
            .next()
            .unwrap_or_default()
    } else {
        field.name.as_deref().unwrap_or_default()
    };
    let mut result = String::new();
    let mut upper = true;
    for ch in name.chars() {
        if ch.is_ascii_alphabetic() {
            result.push(if upper { ch.to_ascii_uppercase() } else { ch });
            upper = false;
        } else if ch.is_ascii_digit() {
            result.push(ch);
            upper = true;
        } else {
            upper = true;
        }
    }
    if matches!(
        result.as_str(),
        "Class"
            | "DefaultInstanceForType"
            | "ParserForType"
            | "SerializedSize"
            | "AllFields"
            | "DescriptorForType"
            | "InitializationErrorString"
            | "UnknownFields"
            | "CachedSize"
    ) {
        result.push('_');
    }
    result
}

impl WireField<'_> {
    fn repeated(self) -> bool {
        self.field.label == Some(prost_types::field_descriptor_proto::Label::Repeated as i32)
    }
    fn name(self) -> String {
        let name = proto_field_name(self.field);
        let collision = self.message.field.iter().any(|other| {
            if other.number == self.field.number {
                return false;
            }
            let other_name = proto_field_name(other);
            let other_repeated = WireField {
                field: other,
                message: self.message,
            }
            .repeated();
            name == other_name
                || (self.repeated()
                    && !other_repeated
                    && (other_name == format!("{name}Count")
                        || other_name == format!("{name}List")))
                || (!self.repeated()
                    && other_repeated
                    && (name == format!("{other_name}Count")
                        || name == format!("{other_name}List")))
        });
        if collision {
            format!("{name}{}", self.field.number.unwrap_or_default())
        } else {
            name
        }
    }
}

impl Context<'_> {
    fn proto_field(&self, proto: &PlannedProtoTypeInfo, name: &str) -> WireField<'_> {
        let message = &self
            .descriptors
            .message(&proto.full_name)
            .expect("planned protobuf message")
            .descriptor;
        WireField {
            field: message
                .field
                .iter()
                .find(|f| f.name.as_deref() == Some(name))
                .expect("planned protobuf field"),
            message,
        }
    }
    fn map_field<'a>(&'a self, field: WireField<'a>, name: &str) -> WireField<'a> {
        let message = &self
            .descriptors
            .message(
                field
                    .field
                    .type_name
                    .as_deref()
                    .expect("map entry type")
                    .trim_start_matches('.'),
            )
            .expect("map entry message")
            .descriptor;
        WireField {
            field: message
                .field
                .iter()
                .find(|f| f.name.as_deref() == Some(name))
                .expect("map entry field"),
            message,
        }
    }
    fn need(&self, feature: RuntimeFeature) {
        self.runtime_needs.borrow_mut().features.insert(feature);
    }
    fn variable(&self, prefix: &str) -> String {
        let index = self.variables.get();
        self.variables.set(index + 1);
        format!("{prefix}{index}")
    }
    /// Returns the converter parameter of `toProto` and `fromProto`, and records that the model
    /// being rendered uses it.
    fn converter(&self) -> &'static str {
        self.converter_used.set(true);
        "converter"
    }
    fn runtime(&self) -> String {
        format!("{}.NexgenRuntime", self.root)
    }
    fn named(&self, full: &str, fallback: &str) -> String {
        self.names
            .get(full)
            .cloned()
            .unwrap_or_else(|| format!("{}.{}", self.package, fallback.to_upper_camel_case()))
    }
    fn type_args(&self, params: &[TypeParameterUsage]) -> String {
        if params.is_empty() {
            String::new()
        } else {
            format!(
                "<{}>",
                params
                    .iter()
                    .map(|p| self.parameter_name(&p.parameter.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
    fn parameter_name(&self, name: &str) -> String {
        self.parameter_names
            .get(name)
            .expect("registered Java type parameter")
            .clone()
    }
    fn ty(&self, ty: &PlannedType) -> String {
        match ty {
            TypeSpec::Bool => "Boolean".into(),
            TypeSpec::Int(IntSpec::I32 | IntSpec::U32) => "Integer".into(),
            TypeSpec::Int(IntSpec::I64 | IntSpec::U64) => "Long".into(),
            TypeSpec::Float => "Double".into(),
            TypeSpec::String => "String".into(),
            TypeSpec::Bytes => "byte[]".into(),
            TypeSpec::Option(inner) => self.ty(inner),
            TypeSpec::List(inner) => format!("java.util.List<{}>", self.ty(inner)),
            TypeSpec::Map(k, v) => format!("java.util.Map<{}, {}>", self.ty(k), self.ty(v)),
            TypeSpec::Tuple(items) => {
                self.runtime_needs.borrow_mut().tuples.insert(items.len());
                if items.is_empty() {
                    return format!("{}.Tuple0", self.runtime());
                }
                format!(
                    "{}.Tuple{}<{}>",
                    self.runtime(),
                    items.len(),
                    items
                        .iter()
                        .map(|t| self.ty(t))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            TypeSpec::Result { ok, err } => {
                self.need(RuntimeFeature::Result);
                format!(
                    "{}.Result<{}, {}>",
                    self.runtime(),
                    ok.as_ref().map(|t| self.ty(t)).unwrap_or("Void".into()),
                    err.as_ref().map(|t| self.ty(t)).unwrap_or("Void".into())
                )
            }
            TypeSpec::TypeParameter(p) => self.parameter_name(&p.name),
            TypeSpec::Record(r) => format!(
                "{}{}",
                self.named(&r.full_name, &r.model_name),
                self.type_args(&self.spec.record_type_parameters(&r.full_name))
            ),
            TypeSpec::Enum(e) => self.named(&e.full_name, &e.name),
            TypeSpec::Flags(f) => {
                format!("java.util.EnumSet<{}>", self.named(&f.full_name, &f.name))
            }
            TypeSpec::Variant(v) => format!(
                "{}{}",
                self.named(&v.full_name, &v.name),
                self.type_args(&self.spec.variant_type_parameters(&v.full_name))
            ),
            TypeSpec::Resource(r) => self.named(&r.type_name, &r.type_name),
            TypeSpec::External(ExternalTypeSpec::Alias(a)) => a
                .type_name
                .value()
                .map(str::to_string)
                .unwrap_or_else(|| self.ty(&a.target)),
            TypeSpec::External(ExternalTypeSpec::Proto(p)) => match p {
                PlannedProtoType::Message(m) => m
                    .replacement
                    .as_ref()
                    .and_then(|r| r.type_name.value())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        m.authored_type
                            .as_ref()
                            .map(|t| self.ty(t))
                            .unwrap_or_else(|| proto_name(&m.proto))
                    }),
                PlannedProtoType::Enum(e) => e
                    .replacement
                    .as_ref()
                    .and_then(|r| r.type_name.value())
                    .map(str::to_string)
                    .unwrap_or_else(|| proto_name(&e.proto)),
            },
            TypeSpec::External(ExternalTypeSpec::Json(j)) => j.model_name.clone(),
        }
    }
    fn field_ty(&self, field: &RecordFieldSpec<PlannedFamily>) -> String {
        if field.function.is_some() && field.data.wire_binding.is_none() {
            let callable = format!("{}Function", field.name.to_upper_camel_case());
            if let Some(alternate) = field
                .function
                .as_ref()
                .and_then(|f| f.alternate_type.as_ref())
            {
                self.need(RuntimeFeature::FunctionReference);
                return format!(
                    "{}.FunctionReference<{callable}, {}>",
                    self.runtime(),
                    self.ty(alternate)
                );
            }
            return callable;
        }
        field
            .annotation
            .as_ref()
            .and_then(|v| v.value())
            .map(str::to_string)
            .unwrap_or_else(|| self.ty(&field.field_type))
    }
    fn helper(&self, expression: &str) -> String {
        if self.support.is_empty() {
            expression.into()
        } else {
            format!("{}.{expression}", self.support)
        }
    }
    fn record(&self, record: &Record) -> String {
        let params = self.spec.record_type_parameters(&record.full_name);
        self.render_record(record, &params, false)
    }
    fn render_record(
        &self,
        record: &Record,
        params: &[TypeParameterUsage],
        options: bool,
    ) -> String {
        let name = record.name.to_upper_camel_case();
        let args = self.type_args(&params);
        let fields = record
            .fields
            .values()
            .filter(|f| !f.origin.as_ref().is_some_and(FieldPolicy::is_omitted))
            .collect::<Vec<_>>();
        let mut out = String::new();
        render_java_doc_comment(&mut out, "", record.doc.value(), &[]);
        render_experimental(&mut out, "", record.experimental);
        if record.data.proto.is_some() {
            writeln!(
                out,
                "@io.temporal.common.converter.TransferTypeConvertible({name}.Converter.class)"
            )
            .unwrap();
        }
        writeln!(
            out,
            "@SuppressWarnings({{\"unchecked\", \"rawtypes\"}})\npublic final class {name}{args} {{"
        )
        .unwrap();
        for f in &fields {
            if let Some(function) = &f.function {
                if f.data.wire_binding.is_none() {
                    let result = match &function.result {
                        FunctionResultSpec::Authored(ty) => self.ty(ty),
                        FunctionResultSpec::Annotation(text) => {
                            text.value().unwrap_or("Object").to_string()
                        }
                    };
                    let arguments = match &function.args {
                        FunctionArgsSpec::Fixed(args) => args
                            .iter()
                            .map(|a| format!("{} {}", self.ty(&a.field_type), ident(&a.name)))
                            .collect::<Vec<_>>()
                            .join(", "),
                        FunctionArgsSpec::Varargs { prefix, .. } => prefix
                            .iter()
                            .map(|arg| format!("{} {}", self.ty(&arg.field_type), ident(&arg.name)))
                            .chain(std::iter::once("Object... args".into()))
                            .collect::<Vec<_>>()
                            .join(", "),
                    };
                    writeln!(out, "  @FunctionalInterface public interface {}Function {{ {result} apply({arguments}); }}", f.name.to_upper_camel_case()).unwrap();
                }
            }
            writeln!(
                out,
                "  private final {} {};",
                self.field_ty(f),
                ident(&f.name)
            )
            .unwrap();
        }
        if options && !fields.iter().any(|field| api_field_required(field)) {
            writeln!(out, "  public static {args} {name}{args} getDefaultInstance() {{ return {name}.{args}newBuilder().build(); }}").unwrap();
        }
        let constructor_prefix = if options {
            "  private"
        } else {
            "  @com.fasterxml.jackson.annotation.JsonCreator\n  public"
        };
        writeln!(
            out,
            "{constructor_prefix} {name}({}) {{",
            fields
                .iter()
                .map(|f| {
                    let annotation = if options {
                        String::new()
                    } else {
                        format!(
                            "@com.fasterxml.jackson.annotation.JsonProperty({}) ",
                            literal(&ident(&f.name))
                        )
                    };
                    format!("{annotation}{} {}", self.field_ty(f), ident(&f.name))
                })
                .collect::<Vec<_>>()
                .join(", ")
        )
        .unwrap();
        for f in &fields {
            let n = ident(&f.name);
            if options && api_field_required(f) {
                writeln!(
                    out,
                    "    this.{n} = java.util.Objects.requireNonNull({n}, {});",
                    literal(&n)
                )
                .unwrap();
            } else {
                writeln!(out, "    this.{n} = {n};").unwrap();
            }
        }
        writeln!(out, "  }}").unwrap();
        for f in &fields {
            let description = f.doc.as_ref().and_then(|doc| doc.value());
            render_java_doc_comment(
                &mut out,
                "  ",
                description,
                &[("@return".into(), format!("the {}", ident(&f.name)))],
            );
            writeln!(
                out,
                "  public {} get{}() {{ return {}; }}",
                self.field_ty(f),
                f.name.to_upper_camel_case(),
                ident(&f.name)
            )
            .unwrap();
        }
        if options {
            writeln!(out, "  @Override public boolean equals(Object value) {{\n    if (this == value) return true;\n    if (!(value instanceof {name})) return false;\n    {name} other = ({name}) value;\n    return {};\n  }}",
                if fields.is_empty() { "true".into() } else {
                    fields.iter().map(|f| format!("java.util.Objects.deepEquals(this.{0}, other.{0})", ident(&f.name))).collect::<Vec<_>>().join(" && ")
                }).unwrap();
            writeln!(out, "  @Override public int hashCode() {{ return java.util.Arrays.deepHashCode(new Object[] {{{}}}); }}",
                fields.iter().map(|f| ident(&f.name)).collect::<Vec<_>>().join(", ")).unwrap();
            let values = fields
                .iter()
                .map(|f| {
                    let value = if self.field_ty(f) == "byte[]" {
                        format!("java.util.Arrays.toString({})", ident(&f.name))
                    } else {
                        ident(&f.name)
                    };
                    format!("{} + {value}", literal(&format!("{}=", ident(&f.name))))
                })
                .collect::<Vec<_>>()
                .join(" + \", \" + ");
            let value = if values.is_empty() {
                literal(&format!("{name}{{}}"))
            } else {
                format!("{} + {values} + \"}}\"", literal(&format!("{name}{{")))
            };
            writeln!(
                out,
                "  @Override public String toString() {{ return {value}; }}"
            )
            .unwrap();
        }
        writeln!(out, "  public Builder{args} toBuilder() {{ return newBuilder(this); }}\n  public static {args} Builder{args} newBuilder({name}{args} value) {{ return new Builder{args}(value); }}\n  public static {args} Builder{args} newBuilder() {{ return new Builder{args}(); }}\n  public static final class Builder{args} {{").unwrap();
        for f in &fields {
            let default: String = if (f.function.is_some() && f.data.wire_binding.is_none())
                || (options && api_field_required(f))
            {
                "null".into()
            } else if options && f.default_for(GenerationTarget::Workflow).is_some() {
                // Defaults are evaluated by the operation, not while constructing reusable options.
                "null".into()
            } else if !f.required || matches!(f.field_type, TypeSpec::Option(_)) {
                "null".into()
            } else {
                match f.field_type {
                    TypeSpec::String => "\"\"".into(),
                    TypeSpec::Bool => "false".into(),
                    TypeSpec::Int(IntSpec::I32) => "0".into(),
                    TypeSpec::Int(IntSpec::I64) => "0L".into(),
                    TypeSpec::List(_) => "java.util.Collections.emptyList()".into(),
                    TypeSpec::Map(_, _) => "java.util.Collections.emptyMap()".into(),
                    _ => "null".into(),
                }
            };
            writeln!(
                out,
                "    private {} {} = {default};",
                self.field_ty(f),
                ident(&f.name)
            )
            .unwrap();
        }
        writeln!(out, "    private Builder() {{}}\n    private Builder({name}{args} value) {{\n      if (value == null) return;").unwrap();
        for f in &fields {
            writeln!(out, "      this.{0} = value.{0};", ident(&f.name)).unwrap();
        }
        out.push_str("    }\n");
        for f in &fields {
            render_java_doc_comment(
                &mut out,
                "    ",
                f.doc.as_ref().and_then(|doc| doc.value()),
                &[
                    ("@param value".into(), format!("the {}", ident(&f.name))),
                    ("@return".into(), "this builder".into()),
                ],
            );
            writeln!(
                out,
                "    public Builder{args} set{}({} value) {{ this.{} = value; return this; }}",
                f.name.to_upper_camel_case(),
                self.field_ty(f),
                ident(&f.name)
            )
            .unwrap();
            if options && self.field_ty(f) == "java.util.List<Object>" {
                if matches!(&f.data.wire_binding, Some(PlannedWireFieldBinding::Value { wire_type, .. })
                    if matches!(wire_type.without_option(), TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m)))
                        if m.proto.full_name == "temporal.api.common.v1.Payloads"))
                {
                    writeln!(out, "    public Builder{args} set{}(Object... values) {{ this.{} = values == null ? null : java.util.Arrays.asList(values); return this; }}", f.name.to_upper_camel_case(), ident(&f.name)).unwrap();
                }
            }
        }
        for field in &fields {
            if field.data.wire_binding.is_none() {
                if let Some(alternate) = field
                    .function
                    .as_ref()
                    .and_then(|f| f.alternate_type.as_ref())
                {
                    let callable = format!("{}Function", field.name.to_upper_camel_case());
                    let rt = self.runtime();
                    render_java_doc_comment(
                        &mut out,
                        "    ",
                        field.doc.as_ref().and_then(|doc| doc.value()),
                        &[
                            ("@param value".into(), "the callable".into()),
                            ("@return".into(), "this builder".into()),
                        ],
                    );
                    writeln!(out, "    public Builder{args} set{}Call({callable} value) {{ this.{} = {rt}.FunctionReference.callable(value); return this; }}", field.name.to_upper_camel_case(), ident(&field.name)).unwrap();
                    render_java_doc_comment(
                        &mut out,
                        "    ",
                        field.doc.as_ref().and_then(|doc| doc.value()),
                        &[
                            ("@param value".into(), "the callable name".into()),
                            ("@return".into(), "this builder".into()),
                        ],
                    );
                    writeln!(out, "    public Builder{args} set{}Name({} value) {{ this.{} = {rt}.FunctionReference.named(value); return this; }}", field.name.to_upper_camel_case(), self.ty(alternate), ident(&field.name)).unwrap();
                }
            }
        }
        for field in &fields {
            if let TypeSpec::Record(record_type) = field.field_type.without_option() {
                if let Some(nested) = self
                    .spec
                    .record(&record_type.full_name)
                    .filter(|r| r.flatten_in_api)
                {
                    for nested_field in nested
                        .fields
                        .values()
                        .filter(|f| !f.origin.as_ref().is_some_and(FieldPolicy::is_omitted))
                    {
                        let annotation = nested_field
                            .flattened_annotation
                            .as_ref()
                            .and_then(|v| v.value())
                            .map(str::to_string)
                            .unwrap_or_else(|| self.field_ty(nested_field));
                        let nested_name = self.named(&nested.full_name, &nested.name);
                        render_java_doc_comment(
                            &mut out,
                            "    ",
                            nested_field.doc.as_ref().and_then(|doc| doc.value()),
                            &[
                                (
                                    "@param value".into(),
                                    format!("the {}", ident(&nested_field.name)),
                                ),
                                ("@return".into(), "this builder".into()),
                            ],
                        );
                        writeln!(out, "    public Builder{args} set{}({annotation} value) {{ this.{} = {nested_name}.newBuilder(this.{}).set{}(value).build(); return this; }}", nested_field.name.to_upper_camel_case(), ident(&field.name), ident(&field.name), nested_field.name.to_upper_camel_case()).unwrap();
                    }
                }
            }
        }
        writeln!(
            out,
            "    public {name}{args} build() {{ return new {name}{args}({}); }}\n  }}",
            fields
                .iter()
                .map(|f| ident(&f.name))
                .collect::<Vec<_>>()
                .join(", ")
        )
        .unwrap();
        if let Some(proto) = &record.data.proto {
            out.push_str(&self.proto_record(record, &name, &args, &params, proto));
        }
        out.push_str("}\n");
        out
    }
    fn proto_record(
        &self,
        record: &Record,
        name: &str,
        args: &str,
        params: &[TypeParameterUsage],
        proto: &PlannedProtoTypeInfo,
    ) -> String {
        let p = proto_name(proto);
        let uses_converter = self.converter_records.contains(&record.full_name);
        let converter_param = if uses_converter {
            "io.temporal.common.converter.DataConverter converter"
        } else {
            ""
        };
        self.converter_used.set(false);
        let mut out = format!(
            "  public {p} toProto({converter_param}) {{\n    {p}.Builder proto = {p}.newBuilder();\n"
        );
        for f in record.fields.values() {
            if f.origin.as_ref().is_some_and(FieldPolicy::is_omitted) {
                continue;
            }
            let value = format!("this.{}", ident(&f.name));
            match &f.data.wire_binding {
                Some(PlannedWireFieldBinding::Value {
                    wire_name,
                    wire_type,
                }) => {
                    let field = self.proto_field(proto, wire_name);
                    let expr = self.to_wire(&f.field_type, wire_type, &value, field);
                    let method = match wire_type.without_option() {
                        TypeSpec::Map(_, _) => "putAll",
                        TypeSpec::List(_) => "addAll",
                        _ => "set",
                    };
                    // A required payload can contain a null user value. It still needs
                    // the converter's null representation rather than an absent field.
                    let required_payload = f.required
                        && !matches!(f.field_type, TypeSpec::Option(_))
                        && matches!(wire_type.without_option(), TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m)))
                            if m.proto.full_name == "temporal.api.common.v1.Payload"
                                || (m.proto.full_name == "temporal.api.common.v1.Payloads"
                                    && matches!(f.field_type.without_option(), TypeSpec::TypeParameter(_))));
                    let guard = if required_payload {
                        String::new()
                    } else {
                        format!("if ({value} != null) ")
                    };
                    writeln!(out, "    {guard}proto.{method}{}({expr});", field.name()).unwrap();
                }
                Some(PlannedWireFieldBinding::VariantMembers { members, .. }) => {
                    let required = required_on_wire(f);
                    let missing = missing_required_field(
                        "IllegalStateException",
                        &format!("{name}.{}", f.name.to_lower_camel_case()),
                    );
                    // A required oneof has no null value, so null must not encode as an
                    // unset oneof.
                    let indent = if required {
                        writeln!(out, "    if ({value} == null) {missing}").unwrap();
                        "    "
                    } else {
                        writeln!(out, "    if ({value} != null) {{").unwrap();
                        "      "
                    };
                    if let TypeSpec::Variant(v) = f.field_type.without_option() {
                        if let Some(variant) = self.spec.variant(&v.full_name) {
                            for case in &variant.cases {
                                if let Some(member) =
                                    members.iter().find(|m| m.wire_name == case.wire_name)
                                {
                                    let payload = case
                                        .payload
                                        .as_ref()
                                        .map(|ty| {
                                            self.to_wire(
                                                ty,
                                                &member.wire_type,
                                                &format!("({}) {value}.getValue()", self.ty(ty)),
                                                self.proto_field(proto, &member.wire_name),
                                            )
                                        })
                                        .unwrap_or("true".into());
                                    let tag = format!(
                                        "{value}.getTag() == {}.Tag.{}",
                                        self.ty(&f.field_type).split('<').next().unwrap(),
                                        case.name.to_shouty_snake_case()
                                    );
                                    let setter = format!(
                                        "proto.set{}({payload});",
                                        self.proto_field(proto, &member.wire_name).name()
                                    );
                                    // A payload carrier encodes null with the converter. Other
                                    // members have no null value.
                                    let nullable = case.payload.as_ref().is_none_or(|ty| {
                                        payload_carrier(ty, &member.wire_type).is_some()
                                    });
                                    if nullable {
                                        writeln!(out, "{indent}if ({tag}) {setter}").unwrap();
                                    } else {
                                        writeln!(out, "{indent}if ({tag}) {{\n{indent}  if ({value}.getValue() == null) {missing}\n{indent}  {setter}\n{indent}}}").unwrap();
                                    }
                                }
                            }
                        }
                    }
                    if !required {
                        out.push_str("    }\n");
                    }
                }
                None => (),
            }
        }
        out.push_str("    return proto.build();\n  }\n");
        let converter_param = if uses_converter {
            "io.temporal.common.converter.DataConverter converter, "
        } else {
            ""
        };
        writeln!(out, "  public static {args} {name}{args} fromProto({p} proto, {converter_param}java.lang.reflect.Type modelType) {{\n    Builder{args} builder = {name}.{args}newBuilder();").unwrap();
        for f in record
            .fields
            .values()
            .filter(|f| !f.origin.as_ref().is_some_and(FieldPolicy::is_omitted))
        {
            if let Some(PlannedWireFieldBinding::Value {
                wire_name,
                wire_type,
            }) = &f.data.wire_binding
            {
                let field = self.proto_field(proto, wire_name);
                let suffix = match wire_type.without_option() {
                    TypeSpec::Map(_, _) => "Map",
                    TypeSpec::List(_) => "List",
                    _ => "",
                };
                let value = format!("proto.get{}{suffix}()", field.name());
                let expr = self.from_wire(&f.field_type, wire_type, &value, params, field);
                let description = format!("{name}.{}", f.name.to_lower_camel_case());
                let carrier = payload_carrier(&f.field_type, wire_type);
                if carrier.is_some() && required_on_wire(f) {
                    writeln!(
                        out,
                        "    if (!proto.has{}()) {}",
                        field.name(),
                        missing_required_field("IllegalArgumentException", &description)
                    )
                    .unwrap();
                }
                if carrier == Some(PayloadCarrier::Payloads) {
                    out.push_str(&payload_count_check("    ", &value, &description));
                }
                let condition = if !f.required && f.data.has_presence.unwrap_or(false) {
                    if field.repeated() {
                        format!("if (proto.get{}Count() > 0) ", field.name())
                    } else {
                        format!("if (proto.has{}()) ", field.name())
                    }
                } else {
                    String::new()
                };
                writeln!(
                    out,
                    "    {condition}builder.set{}({expr});",
                    f.name.to_upper_camel_case()
                )
                .unwrap();
            }
            if let Some(PlannedWireFieldBinding::VariantMembers { members, .. }) =
                &f.data.wire_binding
            {
                if let TypeSpec::Variant(v) = f.field_type.without_option() {
                    if let Some(variant) = self.spec.variant(&v.full_name) {
                        let mut decoded_member = false;
                        for case in &variant.cases {
                            if let Some(m) = members.iter().find(|m| m.wire_name == case.wire_name)
                            {
                                let member = self.proto_field(proto, &m.wire_name);
                                let member_value = format!("proto.get{}()", member.name());
                                let payload = case
                                    .payload
                                    .as_ref()
                                    .map(|ty| {
                                        self.from_wire(
                                            ty,
                                            &m.wire_type,
                                            &member_value,
                                            params,
                                            member,
                                        )
                                    })
                                    .unwrap_or_default();
                                let branch = if decoded_member { "} else if" } else { "if" };
                                writeln!(out, "    {branch} (proto.has{}()) {{", member.name())
                                    .unwrap();
                                if case
                                    .payload
                                    .as_ref()
                                    .and_then(|ty| payload_carrier(ty, &m.wire_type))
                                    == Some(PayloadCarrier::Payloads)
                                {
                                    out.push_str(&payload_count_check(
                                        "      ",
                                        &member_value,
                                        &format!("{name}.{}", m.wire_name.to_lower_camel_case()),
                                    ));
                                }
                                writeln!(
                                    out,
                                    "      builder.set{}({}.{}({payload}));",
                                    f.name.to_upper_camel_case(),
                                    self.named(&v.full_name, &v.name),
                                    ident(&case.name)
                                )
                                .unwrap();
                                decoded_member = true;
                            }
                        }
                        if decoded_member {
                            if required_on_wire(f) {
                                let missing = missing_required_field(
                                    "IllegalArgumentException",
                                    &format!("{name}.{}", f.name.to_lower_camel_case()),
                                );
                                writeln!(out, "    }} else {{\n      {missing}").unwrap();
                            }
                            out.push_str("    }\n");
                        }
                    }
                }
            }
        }
        assert!(
            uses_converter || !self.converter_used.get(),
            "record `{}` uses the converter, but the converter analysis did not include it",
            record.full_name
        );
        let (to_args, from_args) = if uses_converter {
            let converter = self.helper("currentDataConverter()");
            (converter.clone(), format!("{converter}, "))
        } else {
            (String::new(), String::new())
        };
        writeln!(out, "    return builder.build();\n  }}\n  public static final class Converter implements io.temporal.common.converter.TransferTypeConverter<{name}> {{\n    public java.lang.reflect.Type getTransferType(java.lang.reflect.Type valueType) {{ return {p}.class; }}\n    public Object toTransferType({name} value) {{ return value == null ? null : value.toProto({to_args}); }}\n    public {name} fromTransferType(Object value, java.lang.reflect.Type valueType) {{ return value == null ? null : fromProto(({p}) value, {from_args}valueType); }}\n  }}").unwrap();
        out
    }
    fn to_wire(
        &self,
        ty: &PlannedType,
        wire: &PlannedType,
        value: &str,
        field: WireField<'_>,
    ) -> String {
        let value = format!("({value})");
        let expression = match ty.without_option() {
            TypeSpec::Record(r) if self.converter_records.contains(&r.full_name) => {
                format!("{value}.toProto({})", self.converter())
            }
            TypeSpec::Record(_) => format!("{value}.toProto()"),
            TypeSpec::Enum(_) => format!("{}.forNumber({value}.getNumber())", self.wire_type(wire)),
            TypeSpec::Flags(flags) => format!(
                "{value}.stream().mapToLong({}::getBit).reduce(0L, (left, right) -> left | right)",
                self.named(&flags.full_name, &flags.name)
            ),
            TypeSpec::Bytes => format!("com.google.protobuf.ByteString.copyFrom({value})"),
            TypeSpec::List(inner) => {
                if let TypeSpec::List(w) = wire.without_option() {
                    let item = self.variable("item");
                    let converted = self.to_wire(inner, w, &item, field);
                    if converted == item || converted == format!("({item})") {
                        value.clone()
                    } else {
                        format!(
                            "{value}.stream().map({item} -> {converted}).collect(java.util.stream.Collectors.toList())"
                        )
                    }
                } else {
                    self.carrier_to_wire(ty, wire, &value)
                }
            }
            TypeSpec::Map(k, v) => {
                if let TypeSpec::Map(wk, wv) = wire.without_option() {
                    let entry = self.variable("entry");
                    let key = self.to_wire(
                        k,
                        wk,
                        &format!("{entry}.getKey()"),
                        self.map_field(field, "key"),
                    );
                    let value_expr = self.to_wire(
                        v,
                        wv,
                        &format!("{entry}.getValue()"),
                        self.map_field(field, "value"),
                    );
                    self.map_expression(&value, &entry, &key, &value_expr)
                } else {
                    self.carrier_to_wire(ty, wire, &value)
                }
            }
            TypeSpec::TypeParameter(_) => self.carrier_to_wire(ty, wire, &value),
            TypeSpec::External(ExternalTypeSpec::Alias(a)) if a.type_name.value().is_none() => {
                self.to_wire(&a.target, wire, &value, field)
            }
            TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) => {
                if let Some(helper) = m.replacement.as_ref().and_then(|r| r.to_proto.value()) {
                    format!("{}({}, {value})", self.helper(helper), self.converter())
                } else if m.proto.full_name.ends_with(".Payload") {
                    format!("{}.toPayload({value}).get()", self.converter())
                } else if m.proto.full_name.ends_with(".Payloads") {
                    format!(
                        "{}.toPayloads({value}.toArray()).orElse(io.temporal.api.common.v1.Payloads.getDefaultInstance())",
                        self.converter()
                    )
                } else if m.replacement.is_some() {
                    format!(
                        "{}({}, {value})",
                        self.helper(&format!("{}ToProto", m.model_name.to_lower_camel_case())),
                        self.converter()
                    )
                } else {
                    value
                }
            }
            TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Enum(e))) => {
                if e.replacement.is_some() {
                    format!("{}.forNumber({value}.getNumber())", self.wire_type(wire))
                } else {
                    value
                }
            }
            _ => match wire.without_option() {
                TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) => m
                    .replacement
                    .as_ref()
                    .and_then(|r| r.to_proto.value())
                    .map(|helper| format!("{}({}, {value})", self.helper(helper), self.converter()))
                    .unwrap_or(value),
                _ => value,
            },
        };
        let numeric = match wire.without_option() {
            TypeSpec::Int(IntSpec::I32)
                if !matches!(ty.without_option(), TypeSpec::Int(IntSpec::I32)) =>
            {
                Some("intValue")
            }
            TypeSpec::Int(IntSpec::I64)
                if !matches!(ty.without_option(), TypeSpec::Int(IntSpec::I64)) =>
            {
                Some("longValue")
            }
            TypeSpec::Float => Some(if field.field.r#type == Some(ProtoType::Float as i32) {
                "floatValue"
            } else {
                "doubleValue"
            }),
            _ => None,
        };
        numeric
            .map(|method| format!("((Number) ({expression})).{method}()"))
            .unwrap_or(expression)
    }
    fn map_expression(&self, values: &str, entry: &str, key: &str, value: &str) -> String {
        let map = self.variable("map");
        format!(
            "{values}.entrySet().stream().collect(java.util.LinkedHashMap::new, ({map}, {entry}) -> {map}.put({key}, {value}), java.util.Map::putAll)"
        )
    }
    fn carrier_to_wire(&self, _ty: &PlannedType, wire: &PlannedType, value: &str) -> String {
        match wire.without_option() {
            TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m)))
                if m.proto.full_name.ends_with(".Payloads") =>
            {
                format!(
                    "{}.toPayloads({value}).orElse(io.temporal.api.common.v1.Payloads.getDefaultInstance())",
                    self.converter()
                )
            }
            _ => format!("{}.toPayload({value}).get()", self.converter()),
        }
    }
    fn reflect_type(&self, ty: &PlannedType, params: &[TypeParameterUsage]) -> String {
        let rt = self.runtime();
        match ty.without_option() {
            TypeSpec::TypeParameter(p) => {
                self.need(RuntimeFeature::Argument);
                format!(
                    "{rt}.argument(modelType, {})",
                    params
                        .iter()
                        .position(|v| v.parameter.full_name == p.full_name)
                        .unwrap_or(0)
                )
            }
            TypeSpec::Record(r) => {
                let parameters = self.spec.record_type_parameters(&r.full_name);
                let raw = self.named(&r.full_name, &r.model_name);
                if parameters.is_empty() {
                    format!("{raw}.class")
                } else {
                    self.need(RuntimeFeature::Parameterized);
                    format!(
                        "{rt}.parameterized({raw}.class, {})",
                        parameters
                            .iter()
                            .map(|p| self.reflect_type(
                                &TypeSpec::TypeParameter(p.parameter.clone()),
                                params
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            TypeSpec::List(inner) => {
                self.need(RuntimeFeature::Parameterized);
                format!(
                    "{rt}.parameterized(java.util.List.class, {})",
                    self.reflect_type(inner, params)
                )
            }
            TypeSpec::Map(k, v) => {
                self.need(RuntimeFeature::Parameterized);
                format!(
                    "{rt}.parameterized(java.util.Map.class, {}, {})",
                    self.reflect_type(k, params),
                    self.reflect_type(v, params)
                )
            }
            _ => {
                let t = self.ty(ty);
                if t.contains('<') {
                    format!(
                        "new com.fasterxml.jackson.core.type.TypeReference<{t}>() {{}}.getType()"
                    )
                } else {
                    format!("{t}.class")
                }
            }
        }
    }
    fn raw_type(&self, ty: &PlannedType, params: &[TypeParameterUsage]) -> String {
        if matches!(ty.without_option(), TypeSpec::TypeParameter(_)) {
            self.need(RuntimeFeature::RawType);
            format!(
                "{}.rawType({})",
                self.runtime(),
                self.reflect_type(ty, params)
            )
        } else {
            format!("{}.class", self.ty(ty).split('<').next().unwrap())
        }
    }
    fn decode_payload(
        &self,
        ty: &PlannedType,
        wire: &PlannedType,
        value: &str,
        params: &[TypeParameterUsage],
    ) -> String {
        let t = self.ty(ty);
        let raw = self.raw_type(ty, params);
        let generic = self.reflect_type(ty, params);
        if matches!(wire.without_option(), TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) if m.proto.full_name.ends_with(".Payloads"))
        {
            format!(
                "({t}) {}.fromPayloads(0, java.util.Optional.of({value}), {raw}, {generic})",
                self.converter()
            )
        } else {
            format!(
                "({t}) {}.fromPayload({value}, {raw}, {generic})",
                self.converter()
            )
        }
    }
    fn decode_sequence(
        &self,
        ty: &PlannedType,
        value: &str,
        params: &[TypeParameterUsage],
    ) -> String {
        self.need(RuntimeFeature::Sequence);
        let element = match ty.without_option() {
            TypeSpec::List(inner) => Some(inner.as_ref()),
            TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) => {
                match m.authored_type.as_deref() {
                    Some(TypeSpec::List(inner)) => Some(inner.as_ref()),
                    _ => None,
                }
            }
            _ => None,
        };
        let (raw, generic) = if let Some(element) = element {
            (
                self.raw_type(element, params),
                self.reflect_type(element, params),
            )
        } else {
            // The ordinary SDK payloads mapping is a raw or Object-valued list.
            let t = self.ty(ty);
            let element = t
                .strip_prefix("java.util.List<")
                .and_then(|t| t.strip_suffix('>'))
                .unwrap_or("Object");
            let raw = format!("{}.class", element.split('<').next().unwrap());
            let generic = if element.contains('<') {
                format!(
                    "new com.fasterxml.jackson.core.type.TypeReference<{element}>() {{}}.getType()"
                )
            } else {
                raw.clone()
            };
            (raw, generic)
        };
        format!(
            "({}) (Object) {}.decodeSequence({value}, {}, {raw}, {generic})",
            self.ty(ty),
            self.runtime(),
            self.converter()
        )
    }
    fn from_wire(
        &self,
        ty: &PlannedType,
        wire: &PlannedType,
        value: &str,
        params: &[TypeParameterUsage],
        field: WireField<'_>,
    ) -> String {
        let t = self.ty(ty);
        match ty.without_option() {
            TypeSpec::String | TypeSpec::Bool => value.into(),
            TypeSpec::Record(r) if self.converter_records.contains(&r.full_name) => format!(
                "{}.fromProto({value}, {}, {})",
                t.split('<').next().unwrap(),
                self.converter(),
                self.reflect_type(ty, params)
            ),
            TypeSpec::Record(_) => format!(
                "{}.fromProto({value}, {})",
                t.split('<').next().unwrap(),
                self.reflect_type(ty, params)
            ),
            TypeSpec::Enum(_) => format!("{t}.fromNumber(({value}).getNumber())"),
            TypeSpec::Flags(flags) => {
                let name = self.named(&flags.full_name, &flags.name);
                let item = self.variable("flag");
                format!(
                    "java.util.Arrays.stream({name}.values()).filter({item} -> (((Number) {value}).longValue() & {item}.getBit()) != 0).collect(java.util.stream.Collectors.toCollection(() -> java.util.EnumSet.noneOf({name}.class)))"
                )
            }
            TypeSpec::Bytes => format!("({value}).toByteArray()"),
            TypeSpec::Float => format!("(double) ({value})"),
            TypeSpec::Int(IntSpec::I32)
                if matches!(wire.without_option(), TypeSpec::Int(IntSpec::I32)) =>
            {
                value.into()
            }
            TypeSpec::Int(IntSpec::I64)
                if matches!(wire.without_option(), TypeSpec::Int(IntSpec::I64)) =>
            {
                value.into()
            }
            TypeSpec::Int(IntSpec::I32) => format!("(int) ({value})"),
            TypeSpec::Int(IntSpec::I64) => format!("(long) ({value})"),
            TypeSpec::List(inner) => {
                if let TypeSpec::List(w) = wire.without_option() {
                    let item = self.variable("item");
                    let converted = self.from_wire(inner, w, &item, params, field);
                    if converted == item {
                        format!("new java.util.ArrayList<>({value})")
                    } else {
                        format!(
                            "({value}).stream().map({item} -> {converted}).collect(java.util.stream.Collectors.toList())"
                        )
                    }
                } else {
                    self.decode_sequence(ty, value, params)
                }
            }
            TypeSpec::Map(k, v) => {
                if let TypeSpec::Map(wk, wv) = wire.without_option() {
                    let entry = self.variable("entry");
                    let key = self.from_wire(
                        k,
                        wk,
                        &format!("{entry}.getKey()"),
                        params,
                        self.map_field(field, "key"),
                    );
                    let val = self.from_wire(
                        v,
                        wv,
                        &format!("{entry}.getValue()"),
                        params,
                        self.map_field(field, "value"),
                    );
                    self.map_expression(&format!("({value})"), &entry, &key, &val)
                } else {
                    format!("({t}) {value}")
                }
            }
            TypeSpec::TypeParameter(_) => self.decode_payload(ty, wire, value, params),
            TypeSpec::External(ExternalTypeSpec::Alias(a)) if a.type_name.value().is_none() => {
                self.from_wire(&a.target, wire, value, params, field)
            }
            TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) => {
                if let Some(helper) = m.replacement.as_ref().and_then(|r| r.from_proto.value()) {
                    format!("{}({}, {value})", self.helper(helper), self.converter())
                } else if m.proto.full_name.ends_with(".Payloads") {
                    self.decode_sequence(ty, value, params)
                } else if m.proto.full_name.ends_with(".Payload") {
                    self.decode_payload(ty, wire, value, params)
                } else if m.replacement.is_some() {
                    format!(
                        "{}({}, {value})",
                        self.helper(&format!("{}FromProto", m.model_name.to_lower_camel_case())),
                        self.converter()
                    )
                } else {
                    format!("({t}) {value}")
                }
            }
            TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Enum(e))) => {
                if e.replacement.is_some() {
                    format!("{t}.forNumber(({value}).getNumber())")
                } else {
                    value.into()
                }
            }
            _ => match wire.without_option() {
                TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) => m
                    .replacement
                    .as_ref()
                    .and_then(|r| r.from_proto.value())
                    .map(|helper| format!("{}({}, {value})", self.helper(helper), self.converter()))
                    .unwrap_or_else(|| format!("({t}) {value}")),
                _ => format!("({t}) {value}"),
            },
        }
    }
    fn wire_type(&self, ty: &PlannedType) -> String {
        match ty.without_option() {
            TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(m))) => {
                proto_name(&m.proto)
            }
            _ => self.ty(ty),
        }
    }
    fn jackson_type(&self, ty: &PlannedType, params: &[TypeParameterUsage]) -> String {
        match ty.without_option() {
            TypeSpec::TypeParameter(p) => format!(
                "modelType.containedTypeOrUnknown({})",
                params
                    .iter()
                    .position(|v| v.parameter.full_name == p.full_name)
                    .unwrap_or(0)
            ),
            TypeSpec::Record(r) => {
                let args = self.spec.record_type_parameters(&r.full_name);
                let raw = self.named(&r.full_name, &r.model_name);
                if args.is_empty() {
                    format!("context.constructType({raw}.class)")
                } else {
                    format!(
                        "context.getTypeFactory().constructParametricType({raw}.class, {})",
                        args.iter()
                            .map(|p| self.jackson_type(
                                &TypeSpec::TypeParameter(p.parameter.clone()),
                                params
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            TypeSpec::List(inner) => format!(
                "context.getTypeFactory().constructCollectionType(java.util.List.class, {})",
                self.jackson_type(inner, params)
            ),
            TypeSpec::Map(k, v) => format!(
                "context.getTypeFactory().constructMapType(java.util.Map.class, {}, {})",
                self.jackson_type(k, params),
                self.jackson_type(v, params)
            ),
            _ => format!("context.constructType({})", self.reflect_type(ty, params)),
        }
    }
    fn variant(&self, v: &VariantSpec<PlannedFamily>) -> String {
        let n = v.name.to_upper_camel_case();
        let params = self.spec.variant_type_parameters(&v.full_name);
        let args = self.type_args(&params);
        let mut out = String::new();
        render_java_doc_comment(&mut out, "", v.doc.value(), &[]);
        render_experimental(&mut out, "", v.experimental);
        writeln!(out,
            "@com.fasterxml.jackson.databind.annotation.JsonDeserialize(using = {n}.Deserializer.class)\npublic final class {n}{args} {{\n  public enum Tag {{"
        ).unwrap();
        // A case's docs go on its tag, which callers read, and on its factory, which
        // callers use to make the case.
        for (index, case) in v.cases.iter().enumerate() {
            render_java_doc_comment(&mut out, "    ", case.doc.value(), &[]);
            let separator = if index + 1 < v.cases.len() { "," } else { "" };
            writeln!(
                out,
                "    @com.fasterxml.jackson.annotation.JsonProperty({}) {}{separator}",
                literal(&case.wire_name),
                case.name.to_shouty_snake_case()
            )
            .unwrap();
        }
        writeln!(out,
            "  }}\n  private final Tag tag;\n  private final Object value;\n  private {n}(Tag tag, Object value) {{ this.tag = tag; this.value = value; }}\n  public Tag getTag() {{ return tag; }}\n  public Object getValue() {{ return value; }}"
        ).unwrap();
        for case in &v.cases {
            let parameter = case
                .payload
                .as_ref()
                .map(|t| format!("{} value", self.ty(t)))
                .unwrap_or_default();
            let value = if case.payload.is_some() {
                "value"
            } else {
                "null"
            };
            render_java_doc_comment(&mut out, "  ", case.doc.value(), &[]);
            writeln!(out, "  public static {args} {n}{args} {}({parameter}) {{ return new {n}{args}(Tag.{}, {value}); }}", ident(&case.name), case.name.to_shouty_snake_case()).unwrap();
        }
        writeln!(out, "  public static final class Deserializer extends com.fasterxml.jackson.databind.JsonDeserializer<{n}> implements com.fasterxml.jackson.databind.deser.ContextualDeserializer {{\n    private final com.fasterxml.jackson.databind.JavaType modelType;\n    public Deserializer() {{ this(null); }}\n    private Deserializer(com.fasterxml.jackson.databind.JavaType modelType) {{ this.modelType = modelType; }}\n    public com.fasterxml.jackson.databind.JsonDeserializer<?> createContextual(com.fasterxml.jackson.databind.DeserializationContext context, com.fasterxml.jackson.databind.BeanProperty property) {{ return new Deserializer(context.getContextualType()); }}\n    public {n} deserialize(com.fasterxml.jackson.core.JsonParser parser, com.fasterxml.jackson.databind.DeserializationContext context) throws java.io.IOException {{\n      com.fasterxml.jackson.databind.JsonNode node = parser.getCodec().readTree(parser);\n      switch (node.get(\"tag\").asText()) {{").unwrap();
        for case in &v.cases {
            let value = case
                .payload
                .as_ref()
                .map(|ty| {
                    format!(
                        "context.readTreeAsValue(node.get(\"value\"), {})",
                        self.jackson_type(ty, &params)
                    )
                })
                .unwrap_or_default();
            writeln!(
                out,
                "        case {}: return {n}.{}({value});",
                literal(&case.wire_name),
                ident(&case.name)
            )
            .unwrap();
        }
        out.push_str("        default: throw new java.io.IOException(\"Unknown variant tag: \" + node.get(\"tag\"));\n      }\n    }\n  }\n}\n");
        out
    }
    fn service(&self, service: &ServiceSpec<PlannedFamily>, name: &str) -> String {
        let mut out = String::new();
        render_experimental(&mut out, "", service.experimental);
        write!(
            out,
            "@io.nexusrpc.Service(name = {})\npublic interface {name} {{\n",
            literal(&service.wire_name)
        )
        .unwrap();
        for op in &service.operations {
            let mut params = BTreeSet::new();
            for ty in [op.input.as_ref(), op.output.as_ref()]
                .into_iter()
                .flatten()
            {
                for p in self.spec.type_parameters(ty) {
                    params.insert(self.parameter_name(&p.parameter.name));
                }
            }
            let generic = if params.is_empty() {
                String::new()
            } else {
                format!("<{}> ", params.into_iter().collect::<Vec<_>>().join(", "))
            };
            let input = op
                .input
                .as_ref()
                .map(|t| format!("{} request", self.ty(t)))
                .unwrap_or_default();
            let output = op
                .output
                .as_ref()
                .map(|t| self.ty(t))
                .unwrap_or("void".into());
            let mut tags = Vec::new();
            for parameter in generic
                .trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                tags.push((format!("@param <{parameter}>"), "the model type".into()));
            }
            if op.input.is_some() {
                tags.push(("@param request".into(), "the operation request".into()));
            }
            if op.output.is_some() {
                tags.push((
                    "@return".into(),
                    op.return_doc
                        .value()
                        .unwrap_or("the operation result")
                        .into(),
                ));
            }
            render_java_doc_comment(&mut out, "  ", op.doc.value(), &tags);
            render_experimental(&mut out, "  ", op.experimental);
            writeln!(
                out,
                "  @io.nexusrpc.Operation(name = {})\n  {generic}{output} {}({input});",
                literal(&op.wire_name),
                ident(&op.name)
            )
            .unwrap();
        }
        out.push_str("}\n");
        out
    }
    fn request_plan(&self, plan: &crate::planning::RequestPlan) -> String {
        use crate::planning::{RequestPlan, RequestPlanSource};
        match plan {
            RequestPlan::Source(RequestPlanSource::ResourceField(field)) => {
                format!("this.{}", ident(field))
            }
            RequestPlan::Source(RequestPlanSource::MethodParam(field)) => ident(field),
            RequestPlan::Construct {
                message_name,
                fields,
            } => {
                let record = crate::generator::resource_plan::record_for_request_name(
                    self.spec,
                    message_name,
                );
                let name = record
                    .map(|r| self.named(&r.full_name, &r.name))
                    .unwrap_or_else(|| message_name.to_upper_camel_case());
                let mut assignments = fields
                    .iter()
                    .map(|f| {
                        format!(
                            ".set{}({})",
                            f.field_name.to_upper_camel_case(),
                            self.request_plan(&f.value)
                        )
                    })
                    .collect::<String>();
                if let Some(record) = record {
                    for field in record.fields.values() {
                        if fields
                            .iter()
                            .any(|assigned| assigned.field_name == field.name)
                        {
                            continue;
                        }
                        let value = field
                            .source_for(GenerationTarget::Workflow)
                            .map(|source| self.helper(source))
                            .or_else(|| {
                                field
                                    .default_for(GenerationTarget::Workflow)
                                    .map(str::to_string)
                            });
                        if let Some(value) = value {
                            write!(
                                assignments,
                                ".set{}({value})",
                                field.name.to_upper_camel_case()
                            )
                            .unwrap();
                        }
                    }
                }
                format!("{name}.newBuilder(){assignments}.build()")
            }
        }
    }
    fn resource(
        &self,
        service: &ServiceSpec<PlannedFamily>,
        resource: &crate::planning::PlannedResource,
    ) -> String {
        let n = resource.type_name.to_upper_camel_case();
        let needs_endpoint = service.endpoint.is_none();
        let mut out = format!("public final class {n} {{\n");
        for f in &resource.fields {
            writeln!(
                out,
                "  private final {} {};\n  public {} get{}() {{ return {}; }}",
                self.ty(&f.kind),
                ident(&f.name),
                self.ty(&f.kind),
                f.name.to_upper_camel_case(),
                ident(&f.name)
            )
            .unwrap();
        }
        if needs_endpoint {
            out.push_str("  private final String endpoint;\n");
        }
        let mut ctor = resource
            .fields
            .iter()
            .map(|f| {
                format!(
                    "@com.fasterxml.jackson.annotation.JsonProperty({}) {} {}",
                    literal(&ident(&f.name)),
                    self.ty(&f.kind),
                    ident(&f.name)
                )
            })
            .collect::<Vec<_>>();
        if needs_endpoint {
            ctor.push(
                "@com.fasterxml.jackson.annotation.JsonProperty(\"endpoint\") String endpoint"
                    .into(),
            );
        }
        writeln!(
            out,
            "  @com.fasterxml.jackson.annotation.JsonCreator\n  public {n}({}) {{",
            ctor.join(", ")
        )
        .unwrap();
        for f in &resource.fields {
            writeln!(out, "    this.{} = {};", ident(&f.name), ident(&f.name)).unwrap();
        }
        if needs_endpoint {
            out.push_str("    this.endpoint = endpoint;\n");
        }
        out.push_str("  }\n");
        if needs_endpoint {
            writeln!(
                out,
                "  public {n} withEndpoint(String endpoint) {{ return new {n}({}); }}",
                resource
                    .fields
                    .iter()
                    .map(|f| format!("this.{}", ident(&f.name)))
                    .chain(std::iter::once("endpoint".into()))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .unwrap();
        }
        for method in resource
            .methods_for(GenerationTarget::Workflow)
            .filter(|_| {
                crate::nexgen_config::current()
                    .targets
                    .contains(&GenerationTarget::Workflow)
            })
        {
            let return_ty = method
                .result
                .as_ref()
                .map(|r| match &r.kind {
                    crate::planning::PlannedResourceMethodResultKind::Resource {
                        type_name,
                        ..
                    } => type_name.to_upper_camel_case(),
                    crate::planning::PlannedResourceMethodResultKind::Value(ty) => self.ty(ty),
                })
                .unwrap_or("void".into());
            let args = method
                .params
                .iter()
                .map(|f| {
                    format!(
                        "@com.fasterxml.jackson.annotation.JsonProperty({}) {} {}",
                        literal(&ident(&f.name)),
                        self.ty(&f.kind),
                        ident(&f.name)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                out,
                "  public {return_ty} {}({args}) {{",
                ident(&method.name)
            )
            .unwrap();
            match &method.binding {
                crate::planning::PlannedResourceMethodBindingSpec::Operation {
                    operation_name,
                    request_plan,
                    ..
                } => {
                    let prefix = if needs_endpoint { "endpoint, " } else { "" };
                    let call = format!(
                        "{}.{}({prefix}{})",
                        operations_class(service),
                        service
                            .operations
                            .iter()
                            .find(|op| op.name == *operation_name)
                            .map(request_operation_name)
                            .unwrap_or_else(|| ident(operation_name)),
                        self.request_plan(request_plan)
                    );
                    writeln!(
                        out,
                        "    {}{call};",
                        if return_ty == "void" { "" } else { "return " }
                    )
                    .unwrap();
                }
                crate::planning::PlannedResourceMethodBindingSpec::Stub => {
                    out.push_str("    throw new UnsupportedOperationException(\"No operation is bound to this resource method\");\n");
                }
            }
            out.push_str("  }\n");
        }
        out.push_str("}\n");
        out
    }
    fn context_propagation_field(
        &self,
        operation: &OperationSpec<PlannedFamily>,
    ) -> Result<Option<&RecordFieldSpec<PlannedFamily>>> {
        let Some(key) = operation.context_propagation_header.value() else {
            return Ok(None);
        };
        let model = self.operation_input_record(operation).ok_or_else(|| {
            context_propagation_error(&operation.name, "requires a generated request record")
        })?;
        let field = model.fields.get(key).ok_or_else(|| {
            context_propagation_error(
                &operation.name,
                "header field is not present in the request",
            )
        })?;
        if !field.api_omitted_for(GenerationTarget::Workflow) {
            return Err(context_propagation_error(
                &operation.name,
                "header field must use @nexus.api-omit so context propagation owns its value",
            ));
        }
        Ok(Some(field))
    }
    fn interceptors(&self) -> Result<String> {
        let experimental = self
            .spec
            .services
            .iter()
            .any(|service| service.experimental);
        let mut out = String::from(
            "/** Generated typed system Nexus hooks, separate from ordinary Nexus interception. */\n",
        );
        render_experimental(&mut out, "", experimental);
        out.push_str("public interface SystemNexusWorkflowOutboundInterceptor {\n");
        let mut hooks = Vec::new();
        for service in &self.spec.services {
            for op in &service.operations {
                let output = op
                    .output
                    .as_ref()
                    .map(|t| self.ty(t))
                    .unwrap_or("Void".into());
                let generic_args = op
                    .output
                    .as_ref()
                    .map(|t| self.type_args(&self.spec.type_parameters(t)))
                    .unwrap_or_default();
                let generic = if generic_args.is_empty() {
                    String::new()
                } else {
                    format!("{generic_args} ")
                };
                let method = format!("execute{}", op.name.to_upper_camel_case());
                let signature = format!(
                    "{generic}io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationOutput<{output}> {method}(io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationInput<{output}> input)"
                );
                render_experimental(&mut out, "  ", op.experimental);
                writeln!(out, "  {signature};").unwrap();
                let preparation = self.context_propagation_field(op)?.map(|field| {
                    let model = self.operation_input_record(op).unwrap();
                    let request_type = self.named(&model.full_name, &model.name);
                    let accessor = field.name.to_upper_camel_case();
                    format!(
                        "    {request_type} request = ({request_type}) input.getArg();\n\
                         \x20   request = request.toBuilder().set{accessor}(propagateSystemNexusHeaders(request.get{accessor}(), {}.internal.SystemNexusOperations.serializationContext(input.getService(), input.getOperation(), request))).build();\n\
                         \x20   input = new io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationInput<>(input.getEndpoint(), input.getService(), input.getOperation(), input.getResultClass(), input.getResultType(), request, input.getOptions(), input.getHeaders());\n",
                        self.package
                    )
                });
                hooks.push((signature, method, preparation, op.experimental));
            }
        }
        out.push_str("  /** Forwards each typed hook to the next interceptor without entering ordinary Nexus hooks. */\n");
        render_experimental(&mut out, "  ", experimental);
        out.push_str("  abstract class Base implements SystemNexusWorkflowOutboundInterceptor {\n    protected abstract SystemNexusWorkflowOutboundInterceptor nextSystemNexusInterceptor();\n");
        for (signature, method, _, experimental) in &hooks {
            render_experimental(&mut out, "    ", *experimental);
            writeln!(out, "    @Override public {signature} {{ return nextSystemNexusInterceptor().{method}(input); }}").unwrap();
        }
        out.push_str("  }\n  /** Executes typed hooks through the terminal transport, never through the interceptor chain. */\n");
        render_experimental(&mut out, "  ", experimental);
        out.push_str("  @SuppressWarnings({\"unchecked\", \"rawtypes\"})\n  abstract class Terminal implements SystemNexusWorkflowOutboundInterceptor {\n    protected abstract <R> io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationOutput<R> executeSystemNexusOperation(io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationInput<R> input);\n");
        if hooks
            .iter()
            .any(|(_, _, preparation, _)| preparation.is_some())
        {
            out.push_str("    /** Merges workflow context into wire-ready headers using SDK-owned codec policy. */\n    protected abstract java.util.Map<String, io.temporal.api.common.v1.Payload> propagateSystemNexusHeaders(java.util.Map<String, io.temporal.api.common.v1.Payload> headers, io.temporal.payload.context.SerializationContext context);\n");
        }
        for (signature, _, preparation, experimental) in &hooks {
            render_experimental(&mut out, "    ", *experimental);
            writeln!(
                out,
                "    @Override public {signature} {{\n{}    return executeSystemNexusOperation(input);\n    }}",
                preparation.as_deref().unwrap_or("")
            )
            .unwrap();
        }
        out.push_str("  }\n}\n");
        Ok(out)
    }
    fn registry(&self) -> String {
        let mut out = String::from(
            "/** Generated operation dispatch and serialization context acquisition. */\n@SuppressWarnings({\"unchecked\", \"rawtypes\"})\npublic final class SystemNexusOperations {\n  private SystemNexusOperations() {}\n  public static <R> io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationOutput<R> execute(",
        );
        writeln!(out, "{}.SystemNexusWorkflowOutboundInterceptor interceptor, io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationInput<R> input) {{", self.package).unwrap();
        for service in &self.spec.services {
            for op in &service.operations {
                writeln!(out, "    if ({}.equals(input.getService()) && {}.equals(input.getOperation())) return (io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationOutput<R>) interceptor.execute{}((io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationInput) input);", literal(&service.wire_name), literal(&op.wire_name), op.name.to_upper_camel_case()).unwrap();
            }
        }
        out.push_str("    throw new IllegalArgumentException(\"Unsupported system Nexus operation: \" + input.getService() + \"/\" + input.getOperation());\n  }\n  public static io.temporal.payload.context.SerializationContext serializationContext(String service, String operation, Object request) {\n");
        for service in &self.spec.services {
            for op in &service.operations {
                if let (Some(helper), Some(input)) =
                    (op.serialization_context.value(), op.input.as_ref())
                {
                    writeln!(out, "    if ({}.equals(service) && {}.equals(operation)) return {}(({}) request);", literal(&service.wire_name), literal(&op.wire_name), self.helper(helper), self.ty(input).split('<').next().unwrap()).unwrap();
                }
            }
        }
        out.push_str("    return null;\n  }\n  public static io.temporal.payload.storage.StorageDriverTargetInfo storageTarget(String service, String operation, Object request) {\n");
        for service in &self.spec.services {
            for op in &service.operations {
                if let (Some(helper), Some(input)) = (op.storage_target.value(), op.input.as_ref())
                {
                    let request_type = self
                        .operation_input_record(op)
                        .and_then(|model| model.data.proto.as_ref())
                        .map(proto_name)
                        .unwrap_or_else(|| self.ty(input));
                    writeln!(out, "    if ({}.equals(service) && {}.equals(operation)) return {}(({}) request);", literal(&service.wire_name), literal(&op.wire_name), self.helper(helper), request_type).unwrap();
                }
            }
        }
        out.push_str("    return null;\n  }\n}\n");
        out
    }
    fn operation_input_record(&self, operation: &OperationSpec<PlannedFamily>) -> Option<&Record> {
        let TypeSpec::Record(record) = operation.input.as_ref()?.without_option() else {
            return None;
        };
        self.spec.record(&record.full_name)
    }
    fn operation_api_fields(&self, model: &Record) -> Result<Vec<RecordFieldSpec<PlannedFamily>>> {
        let mut fields = Vec::new();
        for (_, field) in model.api_fields(GenerationTarget::Workflow) {
            if let TypeSpec::Record(nested) = field.field_type.without_option() {
                if let Some(nested) = self
                    .spec
                    .record(&nested.full_name)
                    .filter(|r| field.flatten_in_api || r.flatten_in_api)
                {
                    for (_, child) in nested.api_fields(GenerationTarget::Workflow) {
                        let mut child = child.clone();
                        child.required &= field.required;
                        if child
                            .flattened_annotation
                            .as_ref()
                            .is_some_and(|a| a.value().is_some())
                        {
                            child.annotation = child.flattened_annotation.clone();
                        }
                        fields.push(child);
                    }
                    continue;
                }
            }
            let mut field = field.clone();
            if field.function.is_some() && field.data.wire_binding.is_none() {
                let callable = format!("{}Function", field.name.to_upper_camel_case());
                let qualified = format!("{}.{callable}", self.named(&model.full_name, &model.name));
                field.annotation = Some(SelectedTextSpec {
                    value: Some(self.field_ty(&field).replace(&callable, &qualified)),
                    import: None,
                });
                field.function = None;
            }
            fields.push(field);
        }
        let mut names = BTreeSet::new();
        for field in &fields {
            if !names.insert(ident(&field.name)) {
                return Err(Error::FlattenedApiFieldConflict {
                    type_name: model.full_name.clone(),
                    field: ident(&field.name),
                    conflicting_field: field.name.clone(),
                });
            }
        }
        Ok(fields)
    }
    fn operation_options_name(
        &self,
        service: &ServiceSpec<PlannedFamily>,
        operation: &OperationSpec<PlannedFamily>,
    ) -> String {
        let prefix = if self
            .spec
            .services
            .iter()
            .flat_map(|s| &s.operations)
            .filter(|op| op.name.to_upper_camel_case() == operation.name.to_upper_camel_case())
            .count()
            > 1
        {
            service.name.to_upper_camel_case()
        } else {
            String::new()
        };
        format!("{prefix}{}Options", operation.name.to_upper_camel_case())
    }
    fn options_type_parameters(
        &self,
        fields: &[RecordFieldSpec<PlannedFamily>],
    ) -> Vec<TypeParameterUsage> {
        let mut parameters = BTreeMap::new();
        for field in fields {
            if field
                .annotation
                .as_ref()
                .is_none_or(|a| a.value().is_none())
            {
                for parameter in self.spec.type_parameters(&field.field_type) {
                    parameters
                        .entry(parameter.parameter.full_name.clone())
                        .or_insert(parameter);
                }
            }
        }
        parameters.into_values().collect()
    }
    fn operation_options(
        &self,
        service: &ServiceSpec<PlannedFamily>,
        operation: &OperationSpec<PlannedFamily>,
    ) -> Result<Option<(String, String)>> {
        let Some(model) = self.operation_input_record(operation) else {
            return Ok(None);
        };
        let fields = self.operation_option_fields(service, operation, model)?;
        let parameters = self.options_type_parameters(&fields);
        let fields = fields
            .into_iter()
            .map(|mut field| {
                if field.merge_from_function.is_some() {
                    field.required = false;
                }
                (field.name.clone(), field)
            })
            .collect::<indexmap::IndexMap<_, _>>();
        let name = self.operation_options_name(service, operation);
        let options = RecordSpec {
            name: name.clone(),
            full_name: format!("{}.{}", model.full_name, name),
            doc: SelectedTextSpec {
                value: Some(format!(
                    "Options for the {{@code {}}} operation.",
                    ident(&operation.name)
                )),
                import: None,
            },
            source: None,
            experimental: operation.experimental,
            flatten_in_api: false,
            declared_type_parameters: model.declared_type_parameters.clone(),
            fields,
            data: Default::default(),
        };
        Ok(Some((
            name,
            self.render_record(&options, &parameters, true),
        )))
    }
    fn operation_option_fields(
        &self,
        service: &ServiceSpec<PlannedFamily>,
        operation: &OperationSpec<PlannedFamily>,
        model: &Record,
    ) -> Result<Vec<RecordFieldSpec<PlannedFamily>>> {
        let fields = self.operation_api_fields(model)?;
        let direct = function_api_field_names(model);
        let endpoint_name = operation_metadata_name(&fields, "endpoint");
        let result_type_name = operation_metadata_name(&fields, "resultType");
        let mut fields = fields
            .into_iter()
            .filter(|field| !direct.contains(field.name.as_str()))
            .collect::<Vec<_>>();
        let mut metadata = Vec::new();
        if service.endpoint.is_none() {
            metadata.push((endpoint_name, None));
        }
        if operation
            .output
            .as_ref()
            .is_some_and(|ty| !self.spec.type_parameters(ty).is_empty())
        {
            metadata.push((result_type_name, Some("java.lang.reflect.Type")));
        }
        for (name, java_type) in metadata {
            fields.push(RecordFieldSpec {
                name,
                doc: None,
                annotation: java_type.map(|value| SelectedTextSpec {
                    value: Some(value.into()),
                    import: None,
                }),
                flattened_annotation: None,
                field_type: TypeSpec::String,
                required: true,
                origin: None,
                flatten_in_api: false,
                function: None,
                merge_from_function: None,
                data: Default::default(),
            });
        }
        Ok(fields)
    }
    fn function_result_type(&self, function: &FunctionFieldSpec<PlannedFamily>) -> String {
        function
            .result_type_parameter
            .as_ref()
            .map(|name| self.parameter_name(name))
            .unwrap_or_else(|| match &function.result {
                FunctionResultSpec::Authored(ty) => self.ty(ty),
                FunctionResultSpec::Annotation(text) => {
                    text.value().unwrap_or("Object").to_string()
                }
            })
    }

    fn bound_overloads(&self, model: &Record) -> Vec<BTreeMap<String, BoundFunctionShape>> {
        let mut overloads = vec![BTreeMap::new()];
        for (_, field) in model
            .public_fields()
            .filter(|(_, field)| api_field_required(field))
        {
            let Some(function) = captured_function(field) else {
                continue;
            };
            let result = self.function_result_type(function);
            let void = result == "void" || result == "Void";
            let procedures: &[bool] = if void {
                &[true]
            } else if function.result_type_parameter.is_some() {
                &[false, true]
            } else {
                &[false]
            };
            let max_arity = if function.primary { 6 } else { 1 };
            let mut next = Vec::new();
            for overload in &overloads {
                for arity in 0..=max_arity {
                    for &procedure in procedures {
                        let mut shapes = overload.clone();
                        shapes.insert(field.name.clone(), BoundFunctionShape { arity, procedure });
                        next.push(shapes);
                    }
                }
            }
            overloads = next;
        }
        overloads
    }

    fn request_builder_helper(
        &self,
        service: &ServiceSpec<PlannedFamily>,
        operation: &OperationSpec<PlannedFamily>,
        generic: &str,
    ) -> Result<String> {
        let Some(model) = self.operation_input_record(operation) else {
            return Ok(String::new());
        };
        if !has_bound_functions(model) {
            return Ok(String::new());
        }
        let option_fields = self.operation_option_fields(service, operation, model)?;
        let options_args = self.type_args(&self.options_type_parameters(&option_fields));
        let options_type = format!(
            "{}.{}{options_args}",
            self.package,
            self.operation_options_name(service, operation)
        );
        let input = self.ty(operation.input.as_ref().unwrap());
        let input_class = input.split('<').next().unwrap();
        let args = self.type_args(&self.spec.record_type_parameters(&model.full_name));
        let method = operation_helper_name(service, operation, "new", "RequestBuilder");
        let mut out = format!(
            "  private static {generic}{input_class}.Builder{args} {method}({options_type} options) {{\n"
        );
        out.push_str(&self.request_builder_initialization(model, "options", "builder")?);
        out.push_str("    return builder;\n  }\n");
        Ok(out)
    }

    fn request_builder_initialization(
        &self,
        model: &Record,
        options: &str,
        builder: &str,
    ) -> Result<String> {
        let fields = self.operation_api_fields(model)?;
        let direct = function_api_field_names(model);
        let input_class = self.named(&model.full_name, &model.name);
        let args = self.type_args(&self.spec.record_type_parameters(&model.full_name));
        let mut out = format!(
            "    java.util.Objects.requireNonNull({options}, \"options\");\n    {input_class}.Builder{args} {builder} = {input_class}.{args}newBuilder();\n"
        );
        for field in fields
            .iter()
            .filter(|field| !direct.contains(field.name.as_str()) && !required_after_merge(field))
        {
            let name = field.name.to_upper_camel_case();
            let optional_group =
                model
                    .api_fields(GenerationTarget::Workflow)
                    .find_map(|(_, parent)| {
                        if parent.required {
                            return None;
                        }
                        let TypeSpec::Record(nested) = parent.field_type.without_option() else {
                            return None;
                        };
                        let nested = self.spec.record(&nested.full_name)?;
                        if !(parent.flatten_in_api || nested.flatten_in_api)
                            || !nested.fields.values().any(|child| {
                                child.default_for(GenerationTarget::Workflow).is_some()
                            })
                            || !nested.fields.values().any(|child| child.name == field.name)
                        {
                            return None;
                        }
                        Some(
                            nested
                                .api_fields(GenerationTarget::Workflow)
                                .map(|(_, child)| {
                                    format!(
                                        "{options}.get{}() != null",
                                        child.name.to_upper_camel_case()
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(" || "),
                        )
                    });
            if let Some(condition) = &optional_group {
                writeln!(out, "    if ({condition}) {{").unwrap();
            }
            if let Some(default) = field.default_for(GenerationTarget::Workflow) {
                writeln!(out, "    {builder}.set{name}({options}.get{name}() == null ? {default} : {options}.get{name}());").unwrap();
            } else if api_field_required(field) {
                writeln!(out, "    {builder}.set{name}({options}.get{name}());").unwrap();
            } else {
                writeln!(
                    out,
                    "    if ({options}.get{name}() != null) {builder}.set{name}({options}.get{name}());"
                )
                .unwrap();
            }
            if optional_group.is_some() {
                out.push_str("    }\n");
            }
        }
        for field in model.fields.values() {
            if let Some(source) = field.source_for(GenerationTarget::Workflow) {
                writeln!(
                    out,
                    "    {builder}.set{}({});",
                    field.name.to_upper_camel_case(),
                    self.helper(source)
                )
                .unwrap();
            }
        }
        Ok(out)
    }

    fn public_operation(
        &self,
        service: &ServiceSpec<PlannedFamily>,
        operation: &OperationSpec<PlannedFamily>,
        generic: &str,
        result_type: &str,
        generic_output: bool,
        shapes: Option<&BTreeMap<String, BoundFunctionShape>>,
        shared_bound: bool,
    ) -> Result<String> {
        let typed = shapes.is_some();
        let Some(model) = self.operation_input_record(operation) else {
            return Ok(String::new());
        };
        let fields = self.operation_api_fields(model)?;
        let endpoint_field = operation_metadata_name(&fields, "endpoint");
        let result_type_field = operation_metadata_name(&fields, "resultType");
        let direct = function_api_field_names(model);
        let captured_arguments = callable_argument_fields(&fields, model);
        let fields = fields
            .into_iter()
            .filter(|field| !captured_arguments.contains(field.name.as_str()))
            .collect::<Vec<_>>();
        let required = fields
            .iter()
            .filter(|f| direct.contains(f.name.as_str()))
            .collect::<Vec<_>>();
        let mut names = required
            .iter()
            .map(|f| ident(&f.name))
            .collect::<BTreeSet<_>>();
        names.extend(captured_arguments.iter().map(|name| ident(name)));
        names.extend(
            generic
                .trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .split(',')
                .map(|name| name.trim().to_string()),
        );
        names.extend(
            required
                .iter()
                .filter_map(|field| captured_function(field))
                .filter_map(|function| function.result_type_parameter.as_ref())
                .map(|name| self.parameter_name(name)),
        );
        let endpoint = available_identifier("endpoint", &mut names);
        let result_parameter = available_identifier("resultType", &mut names);
        let options = available_identifier("options", &mut names);
        let builder = available_identifier("requestBuilder", &mut names);
        let request = available_identifier("request", &mut names);
        let capture_name = available_identifier("capturedName", &mut names);
        let capture_values = available_identifier("capturedArguments", &mut names);
        let mut merge_sources = BTreeMap::new();
        if typed {
            for field in &fields {
                if let Some(rule) = &field.merge_from_function {
                    let invalid = || {
                        Error::InvalidFunctionMerge {
                        type_name: model.full_name.clone(), field: field.name.clone(),
                        reason: "source must be a directly probed callable with a declared metadata type".into(),
                    }
                    };
                    let source = model.fields.get(&rule.function).ok_or_else(invalid)?;
                    let function = captured_function(source).ok_or_else(invalid)?;
                    let metadata_type = function.call_metadata_type.as_ref().ok_or_else(invalid)?;
                    if !shapes.unwrap().contains_key(&source.name) {
                        return Err(invalid());
                    }
                    merge_sources
                        .entry(rule.function.clone())
                        .or_insert_with(|| {
                            (
                                source.name.clone(),
                                metadata_type.clone(),
                                available_identifier(
                                    &format!("{}Metadata", ident(&source.name)),
                                    &mut names,
                                ),
                            )
                        });
                }
            }
        }
        let mut parameters = Vec::new();
        let mut call_arguments = BTreeMap::new();
        if let Some(shapes) = shapes.filter(|_| !shared_bound) {
            for field in &required {
                if let Some(shape) = shapes.get(&field.name) {
                    call_arguments.insert(
                        field.name.clone(),
                        (1..=shape.arity)
                            .map(|i| {
                                let ty = available_type_parameter("T", &mut names);
                                let name = available_identifier(
                                    &format!("{}Arg{i}", ident(&field.name)),
                                    &mut names,
                                );
                                (ty, name)
                            })
                            .collect::<Vec<_>>(),
                    );
                }
            }
        }
        let generic = if typed && !shared_bound {
            let mut parameters = generic
                .trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect::<BTreeSet<_>>();
            parameters.extend(
                required
                    .iter()
                    .filter(|field| {
                        shapes
                            .unwrap()
                            .get(&field.name)
                            .is_some_and(|shape| !shape.procedure)
                    })
                    .filter_map(|field| captured_function(field))
                    .filter_map(|function| function.result_type_parameter.as_ref())
                    .map(|name| self.parameter_name(name)),
            );
            parameters.extend(call_arguments.values().flatten().map(|(ty, _)| ty.clone()));
            if parameters.is_empty() {
                String::new()
            } else {
                format!(
                    "<{}> ",
                    parameters.into_iter().collect::<Vec<_>>().join(", ")
                )
            }
        } else {
            generic.to_string()
        };
        let mut forwarded = Vec::new();
        let mut invocations = BTreeMap::new();
        for field in &required {
            let name = ident(&field.name);
            let function = captured_function(field).filter(|_| typed);
            let ty = if shared_bound && function.is_some() {
                "Object".into()
            } else if let Some(function) = function {
                let shape = shapes.unwrap()[&field.name];
                let mut types = call_arguments[&field.name]
                    .iter()
                    .map(|(ty, _)| ty.clone())
                    .collect::<Vec<_>>();
                if !shape.procedure {
                    types.push(self.function_result_type(function));
                }
                let suffix = if shape.arity == 0 {
                    String::new()
                } else {
                    shape.arity.to_string()
                };
                let type_args = if types.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", types.join(", "))
                };
                let callable = if shape.procedure { "Proc" } else { "Func" };
                format!("io.temporal.workflow.Functions.{callable}{suffix}{type_args}")
            } else {
                self.field_ty(field)
            };
            parameters.push(format!("{ty} {name}"));
            forwarded.push(name.clone());
            if function.is_some() {
                if shared_bound {
                    let invocation = available_identifier(&format!("{name}Invocation"), &mut names);
                    parameters.push(format!("io.temporal.workflow.Functions.Proc {invocation}"));
                    invocations.insert(field.name.clone(), invocation);
                } else {
                    let args = call_arguments[&field.name]
                        .iter()
                        .map(|(_, name)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    forwarded.push(format!("() -> {name}.apply({args})"));
                }
            }
            if let Some(args) = call_arguments.get(&field.name) {
                for (ty, name) in args {
                    parameters.push(format!("{ty} {name}"));
                }
            } else if let Some(function) = captured_function(field).filter(|_| !typed) {
                let argument = &model.fields[&function.arg_fields[0]];
                let name = ident(&argument.name);
                parameters.push(format!("Object[] {name}"));
                forwarded.push(name);
            }
        }
        let bound_method = operation_helper_name(service, operation, "invoke", "");
        let method = if shared_bound {
            bound_method.clone()
        } else {
            ident(&operation.name)
        };
        let mut out = String::new();
        let options_name = self.operation_options_name(service, operation);
        let option_fields = self.operation_option_fields(service, operation, model)?;
        let args = self.type_args(&self.options_type_parameters(&option_fields));
        let options_type = format!("{}.{options_name}{args}", self.package);
        parameters.push(format!("{options_type} {options}"));
        if !shared_bound {
            let mut tags = generic
                .trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(|name| {
                    let description = if let Some(field) = required.iter().find(|field| {
                        captured_function(field)
                            .and_then(|f| f.result_type_parameter.as_ref())
                            .is_some_and(|parameter| self.parameter_name(parameter) == name)
                    }) {
                        format!("result type of {{@code {}}}", ident(&field.name))
                    } else if let Some((field, index)) =
                        call_arguments.iter().find_map(|(field, args)| {
                            args.iter()
                                .position(|(ty, _)| ty == name)
                                .map(|index| (field, index))
                        })
                    {
                        format!(
                            "type of argument {} to {{@code {}}}",
                            index + 1,
                            ident(field)
                        )
                    } else {
                        "the model value type".into()
                    };
                    (format!("@param <{name}>"), description)
                })
                .collect::<Vec<_>>();
            for parameter in &parameters {
                let name = parameter.rsplit_once(' ').expect("Java method parameter").1;
                let description = if name == options {
                    "options for this operation; must not be null".to_string()
                } else if let Some(field) = required.iter().find(|field| ident(&field.name) == name)
                {
                    field
                        .doc
                        .as_ref()
                        .and_then(|doc| doc.value())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            format!(
                                "the {} {}",
                                ident(&field.name),
                                if typed { "callable" } else { "name" }
                            )
                        })
                } else if let Some((field, index)) =
                    call_arguments.iter().find_map(|(field, args)| {
                        args.iter()
                            .position(|(_, arg)| arg == name)
                            .map(|index| (field, index))
                    })
                {
                    format!(
                        "argument {} passed to {{@code {}}}",
                        index + 1,
                        ident(field)
                    )
                } else if let Some(field) = required.iter().find(|field| {
                    captured_function(field).is_some_and(|function| {
                        function.arg_fields.iter().any(|key| {
                            model
                                .fields
                                .get(key)
                                .is_some_and(|f| ident(&f.name) == name)
                        })
                    })
                }) {
                    format!("arguments supplied to {{@code {}}}", ident(&field.name))
                } else {
                    format!("the {name}")
                };
                tags.push((format!("@param {name}"), description));
            }
            if result_type != "void" {
                tags.push((
                    "@return".into(),
                    operation
                        .return_doc
                        .value()
                        .unwrap_or("the operation result")
                        .to_string(),
                ));
            }
            render_java_doc_comment(&mut out, "  ", operation.doc.value(), &tags);
        }
        let visibility = if shared_bound { "private" } else { "public" };
        render_experimental(&mut out, "  ", operation.experimental);
        writeln!(
            out,
            "  {visibility} static {generic}{result_type} {method}({}) {{",
            parameters.join(", ")
        )
        .unwrap();
        let returned = if result_type == "void" { "" } else { "return " };
        if typed && !shared_bound {
            forwarded.push(options);
            writeln!(
                out,
                "    {returned}{bound_method}({});\n  }}",
                forwarded.join(", ")
            )
            .unwrap();
            return Ok(out);
        }
        let input_type = self.ty(operation.input.as_ref().unwrap());
        let input_class = input_type.split('<').next().unwrap();
        let input_args = self.type_args(&self.spec.record_type_parameters(&model.full_name));
        let new_builder = operation_helper_name(service, operation, "new", "RequestBuilder");
        if has_bound_functions(model) {
            writeln!(
                out,
                "    {input_class}.Builder{input_args} {builder} = {new_builder}({options});"
            )
            .unwrap();
        } else {
            out.push_str(&self.request_builder_initialization(model, &options, &builder)?);
        }
        if generic_output {
            writeln!(
                out,
                "    java.lang.reflect.Type {result_parameter} = {options}.get{}();",
                result_type_field.to_upper_camel_case()
            )
            .unwrap();
        }
        if service.endpoint.is_none() {
            writeln!(
                out,
                "    String {endpoint} = {options}.get{}();",
                endpoint_field.to_upper_camel_case()
            )
            .unwrap();
        }
        if !typed {
            for field in fields.iter().filter(|field| required_after_merge(field)) {
                let name = field.name.to_upper_camel_case();
                writeln!(out, "    {builder}.set{name}(java.util.Objects.requireNonNull({options}.get{name}(), {}));", literal(&ident(&field.name))).unwrap();
            }
        }
        for field in required {
            if let Some(function) = captured_function(field).filter(|_| typed) {
                let extractor = self.helper(function.call_extractor.as_ref().unwrap());
                let arguments = &model.fields[&function.arg_fields[0]].name;
                let name = ident(&field.name);
                let invocation = &invocations[&field.name];
                let assignment = merge_sources
                    .values()
                    .find(|(source, _, _)| source == &field.name)
                    .map(|(_, ty, variable)| format!("{ty} {variable} = "))
                    .unwrap_or_default();
                writeln!(out, "    {assignment}{extractor}({name}, {invocation}, ({capture_name}, {capture_values}) -> {{ {builder}.set{}({capture_name}); {builder}.set{}(java.util.Arrays.asList({capture_values})); }});", field.name.to_upper_camel_case(), arguments.to_upper_camel_case()).unwrap();
                continue;
            }
            if let Some(function) = captured_function(field).filter(|_| !typed) {
                let argument = &model.fields[&function.arg_fields[0]];
                let name = ident(&argument.name);
                writeln!(out, "    {builder}.set{}(java.util.Arrays.asList(java.util.Objects.requireNonNull({name}, {})));", argument.name.to_upper_camel_case(), literal(&name)).unwrap();
            }
            writeln!(
                out,
                "    {builder}.set{}(java.util.Objects.requireNonNull({}, {}));",
                field.name.to_upper_camel_case(),
                ident(&field.name),
                literal(&ident(&field.name))
            )
            .unwrap();
        }
        if typed {
            for field in &fields {
                if let Some(rule) = &field.merge_from_function {
                    let metadata = &merge_sources[&rule.function].2;
                    let value = format!("{options}.get{}()", field.name.to_upper_camel_case());
                    let helper = self.helper(&rule.helper);
                    let merged = format!("{helper}({metadata}, {value})");
                    let merged = if required_after_merge(field) {
                        format!(
                            "java.util.Objects.requireNonNull({merged}, {})",
                            literal(&ident(&field.name))
                        )
                    } else {
                        merged
                    };
                    writeln!(
                        out,
                        "    {builder}.set{}({merged});",
                        field.name.to_upper_camel_case()
                    )
                    .unwrap();
                }
            }
        }
        writeln!(out, "    {input_type} {request} = {builder}.build();").unwrap();
        let mut arguments = Vec::new();
        if service.endpoint.is_none() {
            arguments.push(endpoint);
        }
        arguments.push(request);
        if generic_output {
            arguments.push(result_parameter);
        }
        let returned = if result_type == "void" { "" } else { "return " };
        writeln!(
            out,
            "    {returned}{}({});\n  }}",
            request_operation_name(operation),
            arguments.join(", ")
        )
        .unwrap();
        Ok(out)
    }
    fn operations(&self, service: &ServiceSpec<PlannedFamily>) -> Result<String> {
        let name = operations_class(service);
        let (modifier, visibility) = if service.operations_class.value().is_some() {
            ("abstract", "protected")
        } else {
            ("final", "private")
        };
        let mut out = String::new();
        render_experimental(&mut out, "", service.experimental);
        write!(out,
            "@SuppressWarnings({{\"unchecked\", \"rawtypes\"}})\npublic {modifier} class {name} {{\n  {visibility} {name}() {{}}\n"
        ).unwrap();
        for op in &service.operations {
            if let Some(model) = self.operation_input_record(op) {
                for (_, field) in model.public_fields() {
                    if let Some(rule) = &field.merge_from_function {
                        if model
                            .fields
                            .get(&rule.function)
                            .and_then(captured_function)
                            .is_none()
                        {
                            return Err(Error::InvalidFunctionMerge {
                                type_name: model.full_name.clone(),
                                field: field.name.clone(),
                                reason: "source is not supported by bound-call generation".into(),
                            });
                        }
                    }
                }
            }
            let input = op
                .input
                .as_ref()
                .map(|t| self.ty(t))
                .unwrap_or("Void".into());
            let output = op
                .output
                .as_ref()
                .map(|t| self.ty(t))
                .unwrap_or("Void".into());
            let raw_output = output.split('<').next().unwrap();
            let output_type_parameter = if op
                .output
                .as_ref()
                .is_some_and(|ty| !self.spec.type_parameters(ty).is_empty())
            {
                ", java.lang.reflect.Type resultType"
            } else {
                ""
            };
            let output_type_expression = if output_type_parameter.is_empty() {
                format!("{raw_output}.class")
            } else {
                "resultType".into()
            };
            let mut params = BTreeSet::new();
            for ty in [op.input.as_ref(), op.output.as_ref()]
                .into_iter()
                .flatten()
            {
                for p in self.spec.type_parameters(ty) {
                    params.insert(self.parameter_name(&p.parameter.name));
                }
            }
            let generic = if params.is_empty() {
                String::new()
            } else {
                format!("<{}> ", params.into_iter().collect::<Vec<_>>().join(", "))
            };
            let method = request_operation_name(op);
            let endpoint = literal(service.endpoint.as_deref().unwrap_or(""));
            let resource_result = op
                .data
                .output_resource_return
                .as_ref()
                .map(|r| r.resource_type_name.to_upper_camel_case());
            let result_ty = op
                .output_transform
                .as_ref()
                .and_then(|t| t.type_name.value())
                .or(resource_result.as_deref())
                .unwrap_or(if op.output.is_none() { "void" } else { &output });
            let resource_transform = op.data.output_resource_return.as_ref().map(|resource| {
                let mut values = resource
                    .bindings
                    .iter()
                    .map(|binding| match &binding.source {
                        crate::planning::ResolvedResourceBindingSource::RequestField {
                            field_name,
                            ..
                        } => format!("request.get{}()", field_name.to_upper_camel_case()),
                        crate::planning::ResolvedResourceBindingSource::ResultField {
                            field_name,
                            ..
                        } => format!("result.get{}()", field_name.to_upper_camel_case()),
                    })
                    .collect::<Vec<_>>();
                if service.endpoint.is_none() {
                    values.push("endpoint".into());
                }
                format!(
                    "new {}({})",
                    resource.resource_type_name.to_upper_camel_case(),
                    values.join(", ")
                )
            });
            let direct_resource_transform = if service.endpoint.is_none()
                && matches!(op.output.as_ref(), Some(TypeSpec::Resource(_)))
            {
                Some("result.withEndpoint(endpoint)")
            } else {
                None
            };
            let transform = op
                .output_transform
                .as_ref()
                .and_then(|t| t.transform.value())
                .or(resource_transform.as_deref())
                .or(direct_resource_transform)
                .unwrap_or("result");
            let transform = if transform.split_once('(').is_some_and(|(name, _)| {
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            }) {
                self.helper(transform)
            } else {
                transform.to_string()
            };
            let endpoint = if service.endpoint.is_some() {
                endpoint
            } else {
                "endpoint".into()
            };
            let mut method_parameters = Vec::new();
            if service.endpoint.is_none() {
                method_parameters.push("String endpoint".into());
            }
            let request_parameter = if op.input.is_some() {
                format!("{input} request")
            } else {
                String::new()
            };
            if !request_parameter.is_empty() {
                method_parameters.push(request_parameter.clone());
            }
            if !output_type_parameter.is_empty() {
                method_parameters.push("java.lang.reflect.Type resultType".into());
            }
            let method_parameters = method_parameters.join(", ");
            let argument = if op.input.is_some() {
                "request"
            } else {
                "null"
            };
            let result_statement = if result_ty == "void" {
                "return;".into()
            } else {
                format!("return {transform};")
            };
            out.push_str(&self.request_builder_helper(service, op, &generic)?);
            if !op.api_omitted.contains(&GenerationTarget::Workflow) {
                out.push_str(&self.public_operation(
                    service,
                    op,
                    &generic,
                    result_ty,
                    !output_type_parameter.is_empty(),
                    None,
                    false,
                )?);
            }
            if self
                .operation_input_record(op)
                .is_some_and(has_bound_functions)
            {
                let overloads = self.bound_overloads(self.operation_input_record(op).unwrap());
                for shapes in &overloads {
                    if !op.api_omitted.contains(&GenerationTarget::Workflow) {
                        out.push_str(&self.public_operation(
                            service,
                            op,
                            &generic,
                            result_ty,
                            !output_type_parameter.is_empty(),
                            Some(shapes),
                            false,
                        )?);
                    }
                }
                if let Some(shapes) = overloads.first() {
                    out.push_str(&self.public_operation(
                        service,
                        op,
                        &generic,
                        result_ty,
                        !output_type_parameter.is_empty(),
                        Some(shapes),
                        true,
                    )?);
                }
            }
            let visibility = if self.operation_input_record(op).is_some() {
                ""
            } else {
                "public "
            };
            writeln!(out, "  {visibility}static {generic}{result_ty} {method}({method_parameters}) {{\n    {output} result = ({output}) io.temporal.workflow.Workflow.newUntypedNexusServiceStub({}, io.temporal.workflow.NexusServiceOptions.newBuilder().setEndpoint({endpoint}).build()).execute({}, {raw_output}.class, {output_type_expression}, {argument});\n    {result_statement}\n  }}", literal(&service.wire_name), literal(&op.wire_name)).unwrap();
        }
        out.push_str("}\n");
        Ok(out)
    }
}

#[derive(Clone, Copy)]
struct BoundFunctionShape {
    arity: usize,
    procedure: bool,
}

fn api_field_required(field: &RecordFieldSpec<PlannedFamily>) -> bool {
    field.required
        && !matches!(field.field_type, TypeSpec::Option(_))
        && field.default_for(GenerationTarget::Workflow).is_none()
}

fn required_after_merge(field: &RecordFieldSpec<PlannedFamily>) -> bool {
    field.merge_from_function.is_some()
        && field.required
        && !matches!(field.field_type, TypeSpec::Option(_))
}

fn captured_function(
    field: &RecordFieldSpec<PlannedFamily>,
) -> Option<&FunctionFieldSpec<PlannedFamily>> {
    field.function.as_ref().filter(|function| {
        function.call_extractor.is_some()
            && function.arg_fields.len() == 1
            && matches!(function.args, FunctionArgsSpec::Varargs { .. })
            && field.data.wire_binding.is_some()
    })
}

fn has_bound_functions(model: &Record) -> bool {
    model
        .public_fields()
        .any(|(_, field)| api_field_required(field) && captured_function(field).is_some())
}

fn callable_argument_fields<'a>(
    fields: &[RecordFieldSpec<PlannedFamily>],
    model: &'a RecordSpec<PlannedFamily>,
) -> BTreeSet<&'a str> {
    fields
        .iter()
        .filter(|field| api_field_required(field))
        .filter_map(captured_function)
        .flat_map(|function| &function.arg_fields)
        .filter_map(|key| model.fields.get(key).map(|field| field.name.as_str()))
        .collect()
}

fn function_api_field_names(model: &Record) -> BTreeSet<&str> {
    model
        .public_fields()
        .map(|(_, field)| field)
        .filter_map(|field| field.function.as_ref().map(|function| (field, function)))
        .flat_map(|(field, function)| {
            std::iter::once(field.name.as_str()).chain(
                function
                    .arg_fields
                    .iter()
                    .filter_map(|key| model.fields.get(key).map(|field| field.name.as_str())),
            )
        })
        .collect()
}

fn operation_metadata_name(fields: &[RecordFieldSpec<PlannedFamily>], base: &str) -> String {
    let names = fields
        .iter()
        .map(|field| field.name.to_upper_camel_case())
        .collect::<BTreeSet<_>>();
    let mut name = base.to_string();
    let mut suffix = 2;
    while names.contains(&name.to_upper_camel_case()) {
        name = format!("{base}{suffix}");
        suffix += 1;
    }
    name
}

fn operation_helper_name(
    service: &ServiceSpec<PlannedFamily>,
    operation: &OperationSpec<PlannedFamily>,
    prefix: &str,
    suffix: &str,
) -> String {
    let mut used = service
        .operations
        .iter()
        .flat_map(|op| [ident(&op.name), request_operation_name(op)])
        .collect();
    available_identifier(
        &format!("{prefix}{}{suffix}", operation.name.to_upper_camel_case()),
        &mut used,
    )
}

fn request_operation_name(operation: &OperationSpec<PlannedFamily>) -> String {
    if matches!(
        operation.input.as_ref().map(TypeSpec::without_option),
        Some(TypeSpec::Record(_))
    ) {
        format!("execute{}", operation.name.to_upper_camel_case())
    } else {
        ident(&operation.name)
    }
}

fn available_identifier(base: &str, used: &mut BTreeSet<String>) -> String {
    let mut name = base.to_string();
    while !used.insert(name.clone()) {
        name.push('_');
    }
    name
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RuntimeFeature {
    Parameterized,
    Argument,
    RawType,
    Sequence,
    FunctionReference,
    Result,
}

#[derive(Default)]
struct RuntimeNeeds {
    features: BTreeSet<RuntimeFeature>,
    tuples: BTreeSet<usize>,
}

impl RuntimeNeeds {
    fn is_empty(&self) -> bool {
        self.features.is_empty() && self.tuples.is_empty()
    }
}

fn java_runtime(needs: &RuntimeNeeds, cross_package: bool) -> String {
    let public = cross_package
        || !needs.tuples.is_empty()
        || needs.features.contains(&RuntimeFeature::Result)
        || needs.features.contains(&RuntimeFeature::FunctionReference);
    let mut out = format!(
        "/** Shared conversion helpers used by these generated models. */\n@SuppressWarnings({{\"unchecked\", \"rawtypes\"}})\n{}final class NexgenRuntime {{\n  private NexgenRuntime() {{}}\n",
        if public { "public " } else { "" },
    );
    for feature in &needs.features {
        out.push_str(match feature {
            RuntimeFeature::Parameterized => JAVA_PARAMETERIZED,
            RuntimeFeature::Argument => JAVA_ARGUMENT,
            RuntimeFeature::RawType => JAVA_RAW_TYPE,
            RuntimeFeature::Sequence => JAVA_SEQUENCE,
            RuntimeFeature::FunctionReference => JAVA_FUNCTION_REFERENCE,
            RuntimeFeature::Result => JAVA_RESULT,
        });
    }
    for arity in needs.tuples.iter().copied() {
        let parameters = (0..arity).map(|i| format!("T{i}")).collect::<Vec<_>>();
        let generic = if arity == 0 {
            String::new()
        } else {
            format!("<{}>", parameters.join(", "))
        };
        writeln!(out, "  public static final class Tuple{arity}{generic} {{").unwrap();
        for i in 0..arity {
            writeln!(out, "    public final T{i} item{i};").unwrap();
        }
        writeln!(
            out,
            "    @com.fasterxml.jackson.annotation.JsonCreator\n    public Tuple{arity}({}) {{",
            parameters
                .iter()
                .enumerate()
                .map(|(i, t)| format!(
                    "@com.fasterxml.jackson.annotation.JsonProperty(\"item{i}\") {t} item{i}"
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )
        .unwrap();
        for i in 0..arity {
            writeln!(out, "      this.item{i} = item{i};").unwrap();
        }
        out.push_str("    }\n  }\n");
    }
    out.push_str("}\n");
    out
}

const JAVA_PARAMETERIZED: &str = r###"  public static java.lang.reflect.Type parameterized(final Class<?> raw, final java.lang.reflect.Type... arguments) {
    return new java.lang.reflect.ParameterizedType() {
      public java.lang.reflect.Type getRawType() { return raw; }
      public java.lang.reflect.Type getOwnerType() { return raw.getDeclaringClass(); }
      public java.lang.reflect.Type[] getActualTypeArguments() { return arguments.clone(); }
    };
  }
"###;

const JAVA_ARGUMENT: &str = r###"  public static java.lang.reflect.Type argument(java.lang.reflect.Type type, int index) {
    return type instanceof java.lang.reflect.ParameterizedType ? ((java.lang.reflect.ParameterizedType) type).getActualTypeArguments()[index] : Object.class;
  }
"###;

const JAVA_RAW_TYPE: &str = r###"  public static Class<?> rawType(java.lang.reflect.Type type) {
    return type instanceof Class ? (Class<?>) type : type instanceof java.lang.reflect.ParameterizedType ? (Class<?>) ((java.lang.reflect.ParameterizedType) type).getRawType() : Object.class;
  }
"###;

const JAVA_SEQUENCE: &str = r###"  public static <T> java.util.List<T> decodeSequence(io.temporal.api.common.v1.Payloads payloads, io.temporal.common.converter.DataConverter converter, Class<T> elementClass, java.lang.reflect.Type elementType) {
    java.util.List<T> result = new java.util.ArrayList<>();
    for (io.temporal.api.common.v1.Payload payload : payloads.getPayloadsList()) result.add(converter.fromPayload(payload, elementClass, elementType));
    return result;
  }
"###;

const JAVA_FUNCTION_REFERENCE: &str = r###"  public static final class FunctionReference<F, N> {
    private final F callable; private final N name;
    private FunctionReference(F callable, N name) { this.callable = callable; this.name = name; }
    public static <F, N> FunctionReference<F, N> callable(F value) { return new FunctionReference<>(java.util.Objects.requireNonNull(value), null); }
    public static <F, N> FunctionReference<F, N> named(N value) { return new FunctionReference<>(null, java.util.Objects.requireNonNull(value)); }
    public boolean isNamed() { return name != null; }
    public F getCallable() { return callable; }
    public N getName() { return name; }
  }
"###;

const JAVA_RESULT: &str = r###"  @com.fasterxml.jackson.databind.annotation.JsonDeserialize(using = Result.Deserializer.class)
  public static final class Result<O, E> {
    private final boolean ok; private final Object value;
    private Result(boolean ok, Object value) { this.ok = ok; this.value = value; }
    public static <O, E> Result<O, E> ok(O value) { return new Result<>(true, value); }
    public static <O, E> Result<O, E> err(E value) { return new Result<>(false, value); }
    @com.fasterxml.jackson.annotation.JsonIgnore
    public boolean isOk() { return ok; }
    public String getTag() { return ok ? "ok" : "err"; }
    public Object getValue() { return value; }
    @com.fasterxml.jackson.annotation.JsonIgnore
    public O getOk() { if (!ok) throw new IllegalStateException("Error result"); return (O) value; }
    @com.fasterxml.jackson.annotation.JsonIgnore
    public E getErr() { if (ok) throw new IllegalStateException("Success result"); return (E) value; }
    public static final class Deserializer extends com.fasterxml.jackson.databind.JsonDeserializer<Result> implements com.fasterxml.jackson.databind.deser.ContextualDeserializer {
      private final com.fasterxml.jackson.databind.JavaType type;
      public Deserializer() { this(null); }
      private Deserializer(com.fasterxml.jackson.databind.JavaType type) { this.type = type; }
      public com.fasterxml.jackson.databind.JsonDeserializer<?> createContextual(com.fasterxml.jackson.databind.DeserializationContext context, com.fasterxml.jackson.databind.BeanProperty property) { return new Deserializer(context.getContextualType()); }
      public Result deserialize(com.fasterxml.jackson.core.JsonParser parser, com.fasterxml.jackson.databind.DeserializationContext context) throws java.io.IOException {
        com.fasterxml.jackson.databind.JsonNode node = parser.getCodec().readTree(parser);
        String tag = node.get("tag").asText();
        if (!"ok".equals(tag) && !"err".equals(tag)) throw new java.io.IOException("Unknown result tag: " + tag);
        boolean ok = "ok".equals(tag);
        Object value = context.readTreeAsValue(node.get("value"), type.containedTypeOrUnknown(ok ? 0 : 1));
        return new Result(ok, value);
      }
    }
  }"###;

pub(in crate::generator) fn render_java_doc_comment(
    output: &mut String,
    indent: &str,
    summary: Option<&str>,
    tags: &[(String, String)],
) {
    let has_summary = summary.is_some_and(|summary| !summary.trim().is_empty());
    let has_tags = tags
        .iter()
        .any(|(tag, doc)| !tag.trim().is_empty() || !doc.trim().is_empty());
    if !has_summary && !has_tags {
        return;
    }

    output.push_str(indent);
    output.push_str("/**\n");
    if let Some(summary) = summary.map(str::trim).filter(|summary| !summary.is_empty()) {
        for line in summary.lines() {
            push_wrapped_java_doc_line(output, indent, "", "", line.trim());
        }
    }
    if has_summary && has_tags {
        output.push_str(indent);
        output.push_str(" *\n");
    }
    for (tag, doc) in tags {
        let tag = tag.trim();
        let doc = doc.trim();
        if tag.is_empty() && doc.is_empty() {
            continue;
        }
        if doc.is_empty() {
            push_wrapped_java_doc_line(output, indent, "", "", tag);
        } else {
            push_wrapped_java_doc_line(output, indent, &format!("{tag} "), "    ", doc);
        }
    }
    output.push_str(indent);
    output.push_str(" */\n");
}

fn push_wrapped_java_doc_line(
    output: &mut String,
    indent: &str,
    first_prefix: &str,
    continuation_prefix: &str,
    text: &str,
) {
    let max_width = JAVA_FORMAT_LINE_LENGTH.saturating_sub(indent.chars().count() + 3);
    if text.trim().is_empty() {
        output.push_str(indent);
        output.push_str(" *\n");
        return;
    }

    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace("*/", "* /")
        .replace('\\', "&#92;");
    let mut prefix = first_prefix;
    let mut current = String::new();
    for word in escaped.split_whitespace() {
        let prefix_width = prefix.chars().count();
        let current_width = current.chars().count();
        let word_width = word.chars().count();
        let separator_width = usize::from(!current.is_empty());
        if current_width > 0
            && prefix_width + current_width + separator_width + word_width > max_width
        {
            output.push_str(indent);
            output.push_str(" * ");
            output.push_str(prefix);
            output.push_str(&current);
            output.push('\n');
            prefix = continuation_prefix;
            current.clear();
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }

    output.push_str(indent);
    output.push_str(" * ");
    output.push_str(prefix);
    output.push_str(&current);
    output.push('\n');
}

fn java_string_literal(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            other => output.push(other),
        }
    }
    output.push('"');
    output
}
