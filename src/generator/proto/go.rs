use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use indexmap::IndexMap;

use crate::error::{Error, Result};
use crate::generator::ExternalModelBackend;
use crate::language::Language;
use crate::planning::ResolvedResourceBindingSource;
use crate::planning::{
    PlannedFamily, PlannedProtoType, PlannedResource, PlannedResourceField, PlannedSpec,
    PlannedType, PlannedWireFieldBinding,
};
use crate::spec::{ExternalTypeSpec, FieldPolicy, RecordSpec};

use crate::generator::go::{
    GoPackageContext, GoVisibility, OperationExecution, PlannedEnumType, PlannedFieldKind,
    PlannedMessageSource, PlannedMessageType, PlannedOperationOutput,
    PlannedOperationResourceReturn, PlannedScalarType, PlannedTypeInfo, PlannedValueType,
    RenderedField, RenderedModel, RenderedService, go_authored_type_annotation,
    go_declaration_name, go_field_name, go_replacement_type_name, go_unexported_name,
    operation_output, planned_field, planned_field_kind, planned_message_type, planned_value_type,
    public_default_punning_zero_for_field, record_for_model_key, render_operation_execution,
    render_operation_future_adapter, render_service_definition, resolve_resource_field_kind,
    split_go_type_decl_name,
};

/// Go callers qualify bindings with the protobuf domain, even when the source
/// lives in a version directory or is named service.proto.
pub fn go_proto_binding_package(proto_package: &str) -> String {
    static VERSION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^v[0-9]+(?:(?:alpha|beta)[0-9]+)?$").expect("valid version pattern")
    });
    match proto_package
        .rsplit('.')
        .find(|part| !part.is_empty() && !VERSION.is_match(part))
    {
        Some(domain) => format!("{}nexus", domain.to_ascii_lowercase()),
        None => "nexusbindings".to_owned(),
    }
}

#[derive(Debug, Default)]
pub(in crate::generator) struct ModelFragments;

/// Describes how a single value (a field element, map value, etc.) converts
/// between its native Go representation and its proto representation.
///
/// Each direction is expressed as a closure over an input expression so the
/// same logic can be reused for singular fields, slice elements, and map
/// values. Conversions never touch raw bytes -- they translate between the
/// native value and a Go proto struct that the Temporal SDK serializes.
pub(in crate::generator) struct GoValueConversion {
    /// The structural shape of the conversion, which determines how the line
    /// builders handle pointers and dereferencing.
    pub(in crate::generator) kind: GoConversionKind,
    /// Produces a decode call or expression. Generated model calls also take
    /// the destination pointer; expression converters ignore that argument.
    pub(in crate::generator) from_proto: Box<dyn Fn(&str, &str) -> String>,
    /// Native type to declare when decoding a generated model into a local.
    pub(in crate::generator) decoded_model_type: Option<String>,
    /// Produces the proto expression from a native expression.
    pub(in crate::generator) to_proto: Box<dyn Fn(&str) -> String>,
    /// Whether the conversion expression returns `(value, error)`.
    pub(in crate::generator) fallible: bool,
    /// Whether the native argument to `to_proto` is pointer-shaped.
    pub(in crate::generator) to_proto_takes_pointer: bool,
    /// Whether the native result from `from_proto` is pointer-shaped.
    pub(in crate::generator) from_proto_returns_pointer: bool,
    /// Whether the generated calls read `cfg`, the System Nexus context of the
    /// enclosing model conversion.
    pub(in crate::generator) uses_system_nexus_context: bool,
}

impl GoValueConversion {
    /// Decodes a fallible conversion into a fresh local named `converted`.
    fn checked_from_proto_lines(&self, expr: &str, error_return: &str) -> Vec<String> {
        let call = (self.from_proto)(expr, "&converted");
        let mut lines = if let Some(native_type) = &self.decoded_model_type {
            vec![
                format!("var converted {native_type}"),
                format!("if err := {call}; err != nil {{"),
            ]
        } else {
            vec![
                format!("converted, err := {call}"),
                "if err != nil {".to_string(),
            ]
        };
        lines.push(format!("\t{error_return}"));
        lines.push("}".to_string());
        lines
    }
}

/// Classifies a value conversion so the line builders know how to bridge
/// pointer/value mismatches between the native field and the converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::generator) enum GoConversionKind {
    /// No conversion: native and proto share the same scalar Go type. The
    /// `from_proto`/`to_proto` closures are the identity.
    Scalar,
    /// A cast between a named Go type and a proto enum type (value to value),
    /// e.g. `enums.WorkflowIdReusePolicy(x)`.
    Enum,
    /// A hand-written override converter pair that is pointer-based on both the
    /// native and proto sides: `FromProto(*Proto) *Native` and
    /// `ToProto(*Native) *Proto`, each returning `nil` for `nil` input. The
    /// converter owns nil passthrough; the caller supplies/consumes pointers.
    OverrideConverter,
    /// A generated model converter: `modelFromProto(cfg, *Proto, *Model) error`
    /// and `modelToProto(cfg, *Model) (*Proto, error)`. Optional fields are
    /// guarded by the caller rather than relying on nil passthrough.
    ModelConverter,
}

/// The result of building a Go proto conversion: either the conversion, or a
/// human-readable reason why the value cannot be converted. Callers attach
/// model/field context and fail generation -- unconvertible values must never
/// be silently omitted from the wire format.
pub(in crate::generator) type GoConversionResult<T> = std::result::Result<T, String>;

#[derive(Debug)]
pub(in crate::generator) struct ModelBackend {
    package: GoPackageContext,
    support_package: Option<String>,
    operation_references: bool,
    imports: RefCell<GoImportCollector>,
    proto_models: BTreeMap<String, PlannedTypeInfo>,
    /// Final local type identifiers, populated after Go visibility is applied.
    model_names: BTreeMap<String, String>,
    model_parameters: BTreeMap<String, Vec<String>>,
    wire_models: RefCell<BTreeMap<String, RenderedModelWire>>,
    /// Models that appear as a top-level Nexus operation input or output, and
    /// therefore need a [`converter.TransferTypeConverter`] so the SDK performs
    /// model<->proto conversion inside the payload converter.
    transfer_models: RefCell<BTreeSet<String>>,
    /// Models whose generated `ToProto` and `FromProto` take the System Nexus
    /// context `cfg`. Other models convert without a System Nexus context.
    context_models: BTreeSet<String>,
}

impl ModelBackend {
    pub(in crate::generator) fn new(
        package: GoPackageContext,
        support_package: Option<String>,
        operation_references: bool,
    ) -> Self {
        let mut imports = GoImportCollector::default();
        // Generated code uses fixed SDK and standard-library import names.
        // Reserve them before assigning aliases to protobuf packages.
        imports.used_aliases.extend(
            [
                "context",
                "errors",
                "fmt",
                "reflect",
                "runtime",
                "strings",
                "time",
                "workflow",
                "temporalworkflow",
                "converter",
                "commonconverter",
                "internal",
                "nexus",
            ]
            .into_iter()
            .map(str::to_string),
        );
        if support_package.is_some() {
            imports.used_aliases.insert("support".to_string());
        }
        if operation_references {
            imports.used_aliases.insert("nexus".to_owned());
        }
        Self {
            package,
            support_package,
            operation_references,
            imports: RefCell::new(imports),
            proto_models: BTreeMap::new(),
            model_names: BTreeMap::new(),
            model_parameters: BTreeMap::new(),
            wire_models: RefCell::new(BTreeMap::new()),
            transfer_models: RefCell::new(BTreeSet::new()),
            context_models: BTreeSet::new(),
        }
    }

    pub(in crate::generator) fn imports(&self) -> Ref<'_, GoImportCollector> {
        self.imports.borrow()
    }

    fn model_name(&self, message: &PlannedMessageType) -> String {
        match self.model_names.get(&message.info.full_name) {
            Some(name) => {
                let (_, arguments) = split_go_type_decl_name(&message.model_name);
                if arguments.is_empty()
                    && let Some(parameters) = self.model_parameters.get(&message.info.full_name)
                    && !parameters.is_empty()
                {
                    format!("{name}[{}]", parameters.join(", "))
                } else {
                    format!("{name}{arguments}")
                }
            }
            None => message.model_name.clone(),
        }
    }

    fn register_support_import(&self) {
        if let Some(path) = &self.support_package
            && !self.package.is_self_import(path)
        {
            self.imports
                .borrow_mut()
                .by_path
                .insert(path.clone(), "support".to_string());
        }
    }

    pub(in crate::generator) fn support_converter(&self, name: String) -> String {
        self.register_support_import();
        self.package.support_reference(&name)
    }

    pub(in crate::generator) fn renders_operation_references(&self) -> bool {
        self.operation_references
    }

    pub(in crate::generator) fn render_operation_references(
        &self,
        plan: &PlannedSpec,
    ) -> Result<String> {
        let mut definitions = String::new();
        for service in &plan.services {
            render_service_definition(&mut definitions, service, |ty| {
                let Some(ty) = ty else {
                    return Ok("nexus.NoValue".to_owned());
                };
                self.value_proto_type(&planned_value_type(ty, plan))
                    .map_err(|reason| Error::UnsupportedType {
                        language: crate::language::Language::Go,
                        context: service.name.clone(),
                        reason,
                    })
            })?;
        }
        Ok(definitions)
    }

    pub(in crate::generator) fn message_proto_type(
        &self,
        message: &PlannedMessageType,
    ) -> Option<String> {
        self.proto_type(&message.info)
            .map(|type_name| format!("*{type_name}"))
    }

    pub(in crate::generator) fn has_message_wire_type(&self, message: &PlannedMessageType) -> bool {
        descriptor_has_go_package(&message.info)
    }

    pub(in crate::generator) fn value_proto_type(
        &self,
        value: &PlannedValueType,
    ) -> GoConversionResult<String> {
        match value {
            PlannedValueType::Scalar(scalar) => Ok(go_scalar_type_expr(scalar).to_string()),
            PlannedValueType::Enum(enum_type) => {
                let info = enum_type
                    .wire_info
                    .as_ref()
                    .ok_or_else(|| "the enum has no proto descriptor info".to_string())?;
                self.proto_type(info).ok_or_else(|| {
                    format!(
                        "proto enum `{}` has no `go_package` option in its descriptor",
                        info.full_name
                    )
                })
            }
            PlannedValueType::Message(message) => {
                self.message_proto_type(message).ok_or_else(|| {
                    format!(
                        "proto message `{}` has no `go_package` option in its descriptor",
                        message.info.full_name
                    )
                })
            }
            _ => Err("the value has no proto-side Go type".to_string()),
        }
    }

    fn proto_type(&self, info: &PlannedTypeInfo) -> Option<String> {
        let proto_ref = go_proto_ref(info)?;
        let alias = self.imports.borrow_mut().register(&proto_ref);
        Some(proto_ref.qualified(&alias))
    }

    pub(in crate::generator) fn record_model(&mut self, key: &str, message: &PlannedMessageType) {
        if let Some(info) = proto_backed_info(message) {
            self.proto_models.insert(key.to_string(), info);
        }
    }

    pub(in crate::generator) fn model_proto_info(&self, key: &str) -> Option<PlannedTypeInfo> {
        self.proto_models.get(key).cloned()
    }

    pub(in crate::generator) fn set_model_wire(&self, key: String, wire: RenderedModelWire) {
        if crate::nexgen_config::current().system_nexus
            && !self
                .package
                .is_self_import("go.temporal.io/sdk/internal/common/converter")
        {
            self.imports.borrow_mut().by_path.insert(
                "go.temporal.io/sdk/internal/common/converter".to_string(),
                "commonconverter".to_string(),
            );
        }
        self.wire_models.borrow_mut().insert(key, wire);
    }

    /// Marks a top-level operation message as needing a transfer-type converter.
    fn mark_transfer_model(&self, message: &PlannedMessageType) {
        let key = &message.info.full_name;
        if self.model_proto_info(key).is_none() {
            return;
        }
        self.transfer_models.borrow_mut().insert(key.to_string());
    }

    /// Whether any transfer-type converter will be emitted. Drives SDK imports.
    pub(in crate::generator) fn renders_transfer_type_converters(&self) -> bool {
        !self.transfer_models.borrow().is_empty()
    }

    pub(in crate::generator) fn render_model_converters(
        &self,
        output: &mut String,
        key: &str,
        model: &RenderedModel,
    ) {
        let wire_models = self.wire_models.borrow();
        let Some(wire) = wire_models.get(key) else {
            return;
        };
        let uses_context = self.context_models.contains(key);
        render_model_converters(output, model, wire, uses_context, &self.package);
        if self.transfer_models.borrow().contains(key) {
            render_model_transfer_type_converter(output, model, uses_context, &self.package);
        }
    }
}

impl ModelBackend {
    /// Returns the proto-backed models whose generated conversions read the
    /// System Nexus context.
    ///
    /// A model that holds a nested model reads the context if the nested model
    /// does. Thus the set grows until no model changes.
    fn models_using_context(&self, api_plan: &PlannedSpec, keys: &[String]) -> BTreeSet<String> {
        let mut models = BTreeSet::new();
        if !crate::nexgen_config::current().system_nexus {
            return models;
        }
        loop {
            let count = models.len();
            for key in keys {
                if models.contains(key) || self.model_proto_info(key).is_none() {
                    continue;
                }
                if record_for_model_key(api_plan, key)
                    .is_some_and(|record| record_uses_context(record, api_plan, &models))
                {
                    models.insert(key.clone());
                }
            }
            if models.len() == count {
                return models;
            }
        }
    }
}

/// Returns whether the field conversions that `build_field_conversions` makes
/// for `record` read the System Nexus context. `models` holds the nested models
/// that take the context.
fn record_uses_context(
    record: &RecordSpec<PlannedFamily>,
    api_plan: &PlannedSpec,
    models: &BTreeSet<String>,
) -> bool {
    record
        .model_fields()
        .chain(
            record
                .sourced_fields()
                .map(|(name, field, _)| (name, field)),
        )
        .any(|(field_name, field)| match &field.data.wire_binding {
            Some(PlannedWireFieldBinding::VariantMembers { members, .. }) => {
                let PlannedType::Variant(reference) =
                    field.field_type.without_option().validation_type()
                else {
                    return false;
                };
                let Some(variant) = api_plan.variant(&reference.full_name) else {
                    return false;
                };
                members.iter().any(|member| {
                    let Some(payload) = variant
                        .cases
                        .iter()
                        .find(|case| case.wire_name == member.wire_name)
                        .and_then(|case| case.payload.as_ref())
                    else {
                        return false;
                    };
                    if matches!(payload.validation_type(), PlannedType::TypeParameter(_))
                        && is_proto_generic_carrier(&member.wire_type)
                    {
                        return true;
                    }
                    match planned_field_kind(payload, api_plan) {
                        PlannedFieldKind::Singular(value) => value_uses_context(&value, models),
                        _ => false,
                    }
                })
            }
            Some(PlannedWireFieldBinding::Value { wire_type, .. })
                if matches!(
                    field.field_type.validation_type(),
                    PlannedType::TypeParameter(_)
                ) && is_proto_generic_carrier(wire_type) =>
            {
                true
            }
            _ => match planned_field(record, field_name, field, api_plan).kind {
                PlannedFieldKind::Singular(value)
                | PlannedFieldKind::Repeated(value)
                | PlannedFieldKind::Map { value, .. } => value_uses_context(&value, models),
            },
        })
}

/// Returns whether `go_value_conversion` reads the System Nexus context for
/// `value`. Override converters take its data converter, and a nested model
/// takes the context if it is in `models`.
fn value_uses_context(value: &PlannedValueType, models: &BTreeSet<String>) -> bool {
    match value {
        PlannedValueType::External { fallback, .. } => value_uses_context(fallback, models),
        PlannedValueType::Message(message) => {
            message.replacement.is_some()
                || message.authored_type.is_some()
                || (message.source == PlannedMessageSource::Proto
                    && models.contains(&message.info.full_name))
        }
        _ => false,
    }
}

impl ExternalModelBackend<PlannedValueType> for ModelBackend {
    type ModelFragments = ModelFragments;
    type WireConversion = GoConversionResult<GoValueConversion>;

    fn prepare(&mut self, _api_plan: &PlannedSpec) -> Result<()> {
        Ok(())
    }

    fn render_models(&self) -> Result<ModelFragments> {
        Ok(ModelFragments)
    }

    fn render_support_files(&self) -> Result<BTreeMap<PathBuf, String>> {
        Ok(BTreeMap::new())
    }

    fn model_type_annotation(&self, model_type: &PlannedValueType) -> Option<String> {
        match model_type {
            PlannedValueType::Enum(enum_type) => enum_type
                .replacement
                .as_ref()
                .and_then(|replacement| go_replacement_type_name(replacement, &self.package))
                .or_else(|| enum_type.name.clone()),
            PlannedValueType::Message(message) => {
                if let Some(replacement) = &message.replacement {
                    return go_replacement_type_name(replacement, &self.package);
                }
                if let Some(authored_type) = &message.authored_type {
                    return Some(go_authored_type_annotation(authored_type));
                }
                Some(self.model_name(message))
            }
            _ => None,
        }
    }

    fn wire_conversion(
        &self,
        model_type: &PlannedValueType,
        _planned_record: Option<&RecordSpec<PlannedFamily>>,
    ) -> Option<GoConversionResult<GoValueConversion>> {
        match model_type {
            PlannedValueType::Scalar(_) => Some(Ok(GoValueConversion {
                kind: GoConversionKind::Scalar,
                from_proto: Box::new(|expr, _| expr.to_string()),
                decoded_model_type: None,
                to_proto: Box::new(|expr| expr.to_string()),
                fallible: false,
                to_proto_takes_pointer: false,
                from_proto_returns_pointer: false,
                uses_system_nexus_context: false,
            })),
            PlannedValueType::Enum(enum_type) => Some(go_enum_conversion(enum_type, self)),
            PlannedValueType::Message(message_type) => {
                Some(go_message_conversion(message_type, self, None))
            }
            _ => None,
        }
    }
}

/// Collects and de-duplicates Go proto imports, assigning a unique alias to
/// each import path. When two distinct import paths request the same alias
/// (e.g. two `v1` packages both aliased `enums`), later ones are suffixed with
/// a numeric disambiguator.
#[derive(Debug, Default)]
pub(in crate::generator) struct GoImportCollector {
    by_path: IndexMap<String, String>,
    used_aliases: BTreeSet<String>,
}

impl GoImportCollector {
    fn register(&mut self, proto_ref: &GoProtoRef) -> String {
        if let Some(existing) = self.by_path.get(&proto_ref.import_path) {
            return existing.clone();
        }
        let mut alias = proto_ref.alias.clone();
        if self.used_aliases.contains(&alias) {
            let mut counter = 2;
            loop {
                let candidate = format!("{}{counter}", proto_ref.alias);
                if !self.used_aliases.contains(&candidate) {
                    alias = candidate;
                    break;
                }
                counter += 1;
            }
        }
        self.used_aliases.insert(alias.clone());
        self.by_path
            .insert(proto_ref.import_path.clone(), alias.clone());
        alias
    }

    pub(in crate::generator) fn paths(&self) -> impl Iterator<Item = (&String, &String)> {
        self.by_path.iter()
    }
}

/// A reference to a Go protobuf type, derived from a proto descriptor's
/// `go_package` file option and the type's fully-qualified name.
#[derive(Debug, Clone)]
struct GoProtoRef {
    import_path: String,
    alias: String,
    type_name: String,
}

impl GoProtoRef {
    fn qualified(&self, alias: &str) -> String {
        format!("{alias}.{}", self.type_name)
    }
}

fn go_proto_ref(info: &PlannedTypeInfo) -> Option<GoProtoRef> {
    let go_package = info
        .file_options
        .as_ref()
        .and_then(|options| options.go_package.as_deref())?;
    let (import_path, alias) = parse_go_package_option(go_package);
    let relative = if info.package.is_empty() {
        info.full_name.as_str()
    } else {
        info.full_name
            .strip_prefix(&format!("{}.", info.package))
            .unwrap_or(&info.full_name)
    };
    Some(GoProtoRef {
        import_path,
        alias,
        type_name: relative.replace('.', "_"),
    })
}

fn parse_go_package_option(go_package: &str) -> (String, String) {
    if let Some((path, alias)) = go_package.split_once(';') {
        (path.to_string(), alias.to_string())
    } else {
        let alias = go_package
            .rsplit('/')
            .next()
            .unwrap_or(go_package)
            .to_string();
        (go_package.to_string(), alias)
    }
}

fn go_scalar_type_expr(scalar: &PlannedScalarType) -> &'static str {
    match scalar {
        PlannedScalarType::Float => "float64",
        PlannedScalarType::Int32 => "int32",
        PlannedScalarType::Int64 => "int64",
        PlannedScalarType::Bool => "bool",
        PlannedScalarType::String => "string",
        PlannedScalarType::Bytes => "[]byte",
    }
}

fn go_enum_conversion(
    enum_type: &PlannedEnumType,
    backend: &ModelBackend,
) -> GoConversionResult<GoValueConversion> {
    let native_type = if let Some(replacement) = &enum_type.replacement {
        go_replacement_type_name(replacement, &backend.package).ok_or_else(|| {
            "the type-replaced enum has no `go=` annotation in its `@nexus.type` directive"
                .to_string()
        })?
    } else {
        enum_type
            .name
            .clone()
            .map(|name| go_declaration_name(&name))
            .ok_or_else(|| "the enum has no generated Go name".to_string())?
    };

    let info = enum_type
        .wire_info
        .as_ref()
        .ok_or_else(|| "the enum has no proto descriptor info".to_string())?;
    let proto_type = backend.proto_type(info).ok_or_else(|| {
        format!(
            "proto enum `{}` has no `go_package` option in its descriptor",
            info.full_name
        )
    })?;

    let native_for_cast = native_type.clone();
    Ok(GoValueConversion {
        kind: GoConversionKind::Enum,
        from_proto: Box::new(move |expr, _| format!("{native_for_cast}(int32({expr}))")),
        decoded_model_type: None,
        to_proto: Box::new(move |expr| format!("{proto_type}({expr})")),
        fallible: false,
        to_proto_takes_pointer: false,
        from_proto_returns_pointer: false,
        uses_system_nexus_context: false,
    })
}

fn go_message_conversion(
    message: &PlannedMessageType,
    backend: &ModelBackend,
    config: Option<&str>,
) -> GoConversionResult<GoValueConversion> {
    let uses_system_nexus_context =
        crate::nexgen_config::current().system_nexus && config.is_some();
    let converter_arg = if crate::nexgen_config::current().system_nexus {
        let dc = config
            .map(|config| format!("{config}.DataConverter"))
            .unwrap_or_else(|| "dc".to_string());
        format!("{dc}, ")
    } else {
        String::new()
    };
    if let Some(replacement) = &message.replacement {
        if let Some(type_name) = go_replacement_type_name(replacement, &backend.package) {
            let from = backend.support_converter(go_from_proto_converter(
                &message.info.full_name,
                replacement,
            ));
            let to = backend
                .support_converter(go_to_proto_converter(&message.info.full_name, replacement));
            let native_is_nilable_value = crate::generator::go::go_type_is_nilable(&type_name);
            let from_arg = converter_arg.clone();
            return Ok(GoValueConversion {
                kind: GoConversionKind::OverrideConverter,
                from_proto: Box::new(move |expr, _| format!("{from}({from_arg}{expr})")),
                decoded_model_type: None,
                to_proto: Box::new(move |expr| format!("{to}({converter_arg}{expr})")),
                fallible: true,
                to_proto_takes_pointer: !native_is_nilable_value,
                from_proto_returns_pointer: !native_is_nilable_value,
                uses_system_nexus_context,
            });
        }
    }

    if message.authored_type.is_some() {
        let from = backend.support_converter(go_default_from_proto_name(&message.info.full_name));
        let to = backend.support_converter(go_default_to_proto_name(&message.info.full_name));
        let from_arg = converter_arg.clone();
        return Ok(GoValueConversion {
            kind: GoConversionKind::OverrideConverter,
            from_proto: Box::new(move |expr, _| format!("{from}({from_arg}{expr})")),
            decoded_model_type: None,
            to_proto: Box::new(move |expr| format!("{to}({converter_arg}{expr})")),
            fallible: true,
            to_proto_takes_pointer: true,
            from_proto_returns_pointer: true,
            uses_system_nexus_context,
        });
    }

    if message.replacement.is_some() {
        return Err(format!(
            "type-replaced message `{}` has no `go=` annotation in its `@nexus.type` directive",
            message.info.full_name
        ));
    }

    if message.source == PlannedMessageSource::Proto {
        let model_name = backend.model_name(message);
        let (ident, arguments) = split_go_type_decl_name(&model_name);
        let base = go_unexported_name(ident);
        let from_proto = format!("{base}FromProto{arguments}");
        let to_proto = format!("{base}ToProto{arguments}");
        let takes_context = backend.context_models.contains(&message.info.full_name);
        let config_arg = if takes_context {
            let config = config.map(str::to_string).unwrap_or_else(|| {
                format!(
                    "&{}{{DataConverter: dc}}",
                    backend.package.system_nexus_context_type()
                )
            });
            format!("{config}, ")
        } else {
            String::new()
        };
        let from_config = config_arg.clone();
        return Ok(GoValueConversion {
            kind: GoConversionKind::ModelConverter,
            from_proto: Box::new(move |expr, out| {
                format!("{from_proto}({from_config}{expr}, {out})")
            }),
            decoded_model_type: Some(backend.model_name(message)),
            to_proto: Box::new(move |expr| format!("{to_proto}({config_arg}{expr})")),
            fallible: true,
            to_proto_takes_pointer: true,
            from_proto_returns_pointer: false,
            uses_system_nexus_context: uses_system_nexus_context && takes_context,
        });
    }

    Err(format!(
        "WIT-native record `{}` has no proto conversion",
        message.model_name
    ))
}

fn leaf_upper_camel(full_name: &str) -> String {
    use heck::ToUpperCamelCase;
    full_name
        .rsplit('.')
        .next()
        .unwrap_or(full_name)
        .to_upper_camel_case()
}

fn go_default_from_proto_name(full_name: &str) -> String {
    format!("{}FromProto", leaf_upper_camel(full_name))
}

fn go_default_to_proto_name(full_name: &str) -> String {
    format!("{}ToProto", leaf_upper_camel(full_name))
}

fn go_from_proto_converter(
    full_name: &str,
    replacement: &crate::spec::TypeReplacementSpec<PlannedFamily>,
) -> String {
    replacement
        .from_proto
        .value()
        .map(str::to_string)
        .unwrap_or_else(|| go_default_from_proto_name(full_name))
}

fn go_to_proto_converter(
    full_name: &str,
    replacement: &crate::spec::TypeReplacementSpec<PlannedFamily>,
) -> String {
    replacement
        .to_proto
        .value()
        .map(str::to_string)
        .unwrap_or_else(|| go_default_to_proto_name(full_name))
}

#[cfg(test)]
mod converter_name_tests {
    use super::{
        go_default_from_proto_name, go_default_to_proto_name, go_from_proto_converter,
        go_to_proto_converter,
    };
    use crate::spec::{SelectedTextSpec, TypeReplacementSpec};

    #[test]
    fn exports_derived_names_but_preserves_authored_go_names() {
        assert_eq!(
            go_default_from_proto_name("temporal.api.HTTPPayload"),
            "HttpPayloadFromProto"
        );
        assert_eq!(
            go_default_to_proto_name("temporal.api.HTTPPayload"),
            "HttpPayloadToProto"
        );
        let replacement = TypeReplacementSpec {
            type_name: SelectedTextSpec::default(),
            from_proto: SelectedTextSpec {
                value: Some("FromHTTPProto".to_string()),
                ..Default::default()
            },
            to_proto: SelectedTextSpec {
                value: Some("ToHTTPProto".to_string()),
                ..Default::default()
            },
        };
        assert_eq!(
            go_from_proto_converter("temporal.api.HTTPPayload", &replacement),
            "FromHTTPProto"
        );
        assert_eq!(
            go_to_proto_converter("temporal.api.HTTPPayload", &replacement),
            "ToHTTPProto"
        );
    }
}

/// Builds the [`GoValueConversion`] for a single planned value type,
/// registering any proto imports it requires.
fn go_value_conversion(
    value: &PlannedValueType,
    api_plan: &PlannedSpec,
    backend: &ModelBackend,
    package: &GoPackageContext,
    config: Option<&str>,
) -> GoConversionResult<GoValueConversion> {
    if let PlannedValueType::External { fallback, .. } = value {
        return go_value_conversion(fallback, api_plan, backend, package, config);
    }
    if let PlannedValueType::Message(message) = value {
        return go_message_conversion(message, backend, config);
    }
    let _ = (api_plan, package);
    backend
        .wire_conversion(value, None)
        .ok_or_else(|| match value {
            PlannedValueType::Flags(_) => "flags values have no Go proto conversion".to_string(),
            PlannedValueType::Variant(_) => {
                "variant values have no Go proto conversion".to_string()
            }
            PlannedValueType::Tuple(_) => "tuple values have no Go proto conversion".to_string(),
            PlannedValueType::Result { .. } => {
                "result values have no Go proto conversion".to_string()
            }
            PlannedValueType::External { .. } => {
                "externally-typed values (via `@nexus.type`) have no Go proto conversion"
                    .to_string()
            }
            PlannedValueType::Unknown => {
                "the proto type could not be resolved from the provided descriptors".to_string()
            }
            _ => "the value has no Go proto conversion".to_string(),
        })?
}

/// Computes the proto field accessor name on a Go proto struct from the WIT
/// proto field name (snake_case -> UpperCamelCase, e.g. `task_queue` ->
/// `TaskQueue`).
fn go_proto_field_name(proto_name: &str) -> String {
    use heck::ToUpperCamelCase;
    proto_name.to_upper_camel_case()
}

fn proto_backed_info(message: &PlannedMessageType) -> Option<PlannedTypeInfo> {
    if message.replacement.is_some() || message.authored_type.is_some() {
        return None;
    }
    if message.source != PlannedMessageSource::Proto {
        return None;
    }
    if message
        .info
        .file_options
        .as_ref()
        .and_then(|options| options.go_package.as_ref())
        .is_none()
    {
        return None;
    }
    Some(message.info.clone())
}

fn descriptor_has_go_package(info: &PlannedTypeInfo) -> bool {
    info.file_options
        .as_ref()
        .and_then(|options| options.go_package.as_ref())
        .is_some()
}

/// Proto serialization metadata for a rendered Go model.
#[derive(Debug)]
pub(in crate::generator) struct RenderedModelWire {
    /// The Go proto type expression (e.g. `"common.ActivityOptions"`) the
    /// model converts to/from, qualified with the resolved import alias.
    pub(in crate::generator) proto_type: String,
    /// Field conversions in rendered model field order, sourced fields last.
    pub(in crate::generator) field_conversions: Vec<RenderedFieldConversion>,
}

/// Per-field proto conversion metadata, carrying the lines/expressions needed
/// to populate the field in `ToProto` and read it in `FromProto`.
#[derive(Debug)]
pub(in crate::generator) struct RenderedFieldConversion {
    /// Lines that assign this field into the `message` proto value, given a
    /// receiver `m`.
    pub(in crate::generator) to_proto_lines: Vec<String>,
    /// Lines that compute this field from `proto`, binding the result to the
    /// struct field of the value under construction.
    pub(in crate::generator) from_proto_lines: Vec<String>,
    /// Whether the lines read `cfg`, the System Nexus context of the model
    /// conversion.
    pub(in crate::generator) uses_system_nexus_context: bool,
}

/// Wire serialization binding for an operation's request and response,
/// allowing the generated operation function to convert native values to/from
/// proto before/after the SDK call.
#[derive(Debug)]
pub(in crate::generator) struct OperationBinding {
    /// Proto type expression for the request (e.g.
    /// `"*workflowservice.SignalWithStartWorkflowExecutionRequest"`).
    input_proto_type: String,
    /// Expression converting the native `request` value to its proto form.
    /// `None` when the request is a generated model carrying a transfer-type
    /// converter -- the SDK then performs the conversion inside the payload
    /// converter, and the model is passed to `ExecuteOperation` as-is.
    input_to_proto: Option<String>,

    /// Proto type expression for the response, or `None` for void operations.
    output_proto_type: Option<String>,
    /// Go type of the generated model the response decodes into directly,
    /// when that model carries a transfer-type converter. `None` when the
    /// response is decoded as a proto and converted in generated code
    /// (override converters, output transforms, resource returns).
    output_model_type: Option<String>,
    /// Expression converting the proto response (bound to `&result`) to its
    /// native form. `None` for void operations.
    output_from_proto: Option<String>,
    /// Whether `output_from_proto` already evaluates to a pointer (override
    /// converters return `*Native`) or to a value that must be addressed
    /// (generated model converters return `Model`).
    output_returns_pointer: bool,
    /// Resource construction binding for proto-backed resource-returning
    /// operations.
    resource_return: Option<RenderedResourceReturn>,
}

#[derive(Debug)]
struct RenderedResourceReturn {
    resource_type_name: String,
    local_lines: Vec<String>,
    field_initializers: Vec<RenderedResourceFieldInitializer>,
    requires_data_converter: bool,
    /// The result record that holds the resource: its type, the resource field, and each
    /// other field with its value.
    holder: Option<(String, String, Vec<(String, String)>)>,
}

#[derive(Debug)]
struct RenderedResourceFieldInitializer {
    expr: String,
}

impl OperationBinding {
    pub(in crate::generator) fn requires_data_converter(&self) -> bool {
        crate::nexgen_config::current().system_nexus
            && (self.input_to_proto.is_some()
                || self.output_from_proto.is_some()
                || self
                    .resource_return
                    .as_ref()
                    .is_some_and(|resource| resource.requires_data_converter))
    }

    pub(in crate::generator) fn input_proto_type(&self) -> &str {
        &self.input_proto_type
    }

    pub(in crate::generator) fn requires_fmt(&self) -> bool {
        self.output_returns_pointer
    }
    pub(in crate::generator) fn returned_resource_type_name(&self) -> Option<&str> {
        self.resource_return
            .as_ref()
            .map(|resource| resource.resource_type_name.as_str())
    }
}

impl ModelBackend {
    /// Populates backend wire conversion metadata for every rendered model this
    /// backend recognizes. Runs after all rendered types are collected and
    /// visibility is applied so conversion logic can reference final model
    /// names without threading backend state through type resolution.
    pub(in crate::generator) fn populate_model_wire_conversions(
        &mut self,
        api_plan: &PlannedSpec,
        models: &IndexMap<String, RenderedModel>,
        visibility: &GoVisibility,
    ) -> Result<()> {
        self.model_names = models
            .iter()
            .map(|(key, model)| {
                let (name, _) = split_go_type_decl_name(&model.name);
                (key.clone(), name.to_string())
            })
            .collect();
        self.model_parameters = models
            .iter()
            .map(|(key, model)| (key.clone(), model.type_parameters.clone()))
            .collect();
        let full_names: Vec<String> = models.keys().cloned().collect();
        self.context_models = self.models_using_context(api_plan, &full_names);
        for full_name in full_names {
            let Some(proto_info) = self.model_proto_info(&full_name) else {
                continue;
            };

            let planned_record = record_for_model_key(api_plan, &full_name);
            // Exported models need converters even without an operation.
            if planned_record.is_some_and(|record| {
                api_plan
                    .types
                    .get(&record.full_name)
                    .is_some_and(|entry| entry.is_module_export())
            }) {
                self.transfer_models.borrow_mut().insert(full_name.clone());
            }

            let proto_type = self
                .message_proto_type(&PlannedMessageType {
                    info: proto_info.clone(),
                    model_name: String::new(),
                    replacement: None,
                    authored_type: None,
                    source: PlannedMessageSource::Proto,
                })
                .ok_or_else(|| Error::UnsupportedProtoConversion {
                    language: Language::Go,
                    context: format!("model `{}`", proto_info.full_name),
                    reason: "its proto descriptor has no `go_package` option".to_string(),
                })?;

            let native_fields = &models[&full_name].fields;
            let field_conversions = match planned_record {
                Some(planned_model) => build_field_conversions(
                    planned_model,
                    native_fields,
                    api_plan,
                    self,
                    visibility,
                )?,
                None => Vec::new(),
            };
            assert!(
                self.context_models.contains(&full_name)
                    || !field_conversions
                        .iter()
                        .any(|conversion| conversion.uses_system_nexus_context),
                "model `{full_name}` reads the System Nexus context, but the context analysis \
                 did not include it"
            );

            self.set_model_wire(
                full_name,
                RenderedModelWire {
                    proto_type,
                    field_conversions,
                },
            );
        }
        Ok(())
    }

    /// Populates wire bindings on operations whose input/output messages are
    /// handled by this backend, registering required imports.
    pub(in crate::generator) fn populate_operation_bindings(
        &self,
        api_plan: &PlannedSpec,
        services: &mut [RenderedService<'_>],
    ) -> Result<()> {
        for (service, planned_service) in services.iter_mut().zip(api_plan.services.iter()) {
            let system_nexus = crate::nexgen_config::current().system_nexus;
            for (rendered_op, planned_op) in service
                .operations
                .iter_mut()
                .zip(planned_service.operations.iter())
            {
                let Some(input) = planned_op
                    .input
                    .as_ref()
                    .and_then(|input| planned_message_type(input, api_plan))
                else {
                    continue;
                };
                let output = operation_output(planned_op, api_plan);
                let Some((input_proto_type, input_conv)) =
                    operation_message_binding(&input, &planned_op.name, "input", self)?
                else {
                    continue;
                };

                // Generated models carry a transfer-type converter, so the SDK
                // converts them to proto inside the payload converter. Anything
                // else (hand-written override converters over types nexgen does
                // not own) uses an eager converter unless policy selection needs
                // the native request in the SDK.
                let input_to_proto = if input_conv.kind == GoConversionKind::ModelConverter {
                    self.mark_transfer_model(&input);
                    None
                } else {
                    if system_nexus && rendered_op.serialization_context_expr.is_some() {
                        return Err(Error::UnsupportedProtoConversion {
                            language: Language::Go,
                            context: format!(
                                "operation `{}` input `{}`",
                                planned_op.name, rendered_op.input_type
                            ),
                            reason: "cannot attach a TransferTypeConverter to an external input type for a system operation with @nexus.serialization-context; use a generated, locally owned request model instead".to_string(),
                        });
                    }
                    let input_arg = match input_conv.kind {
                        GoConversionKind::OverrideConverter => "&request".to_string(),
                        _ => "request".to_string(),
                    };
                    Some((input_conv.to_proto)(&input_arg))
                };
                let has_go_output_transform =
                    planned_op
                        .output_transform
                        .as_ref()
                        .is_some_and(|transform| {
                            transform.type_name.value().is_some()
                                && transform.transform.value().is_some()
                        });
                let resource_return = if let Some(resource_return) =
                    &planned_op.data.output_resource_return
                {
                    let resource = service
                        .resources
                        .iter()
                        .find(|resource| resource.type_name == resource_return.resource_type_name)
                        .ok_or_else(|| Error::InvalidResource {
                            service: planned_service.name.clone(),
                            resource: resource_return.resource_type_name.clone(),
                            reason: "resource-returning operation references an unknown resource"
                                .to_string(),
                        })?;
                    Some(build_rendered_resource_return(
                        planned_service.name.as_str(),
                        resource_return,
                        resource,
                        api_plan,
                        self,
                        &self.package,
                    )?)
                } else {
                    None
                };

                let (
                    output_proto_type,
                    output_model_type,
                    output_from_proto,
                    output_returns_pointer,
                ) = match &output {
                    PlannedOperationOutput::Message(output) => {
                        if planned_op.data.output_resource_return.is_some() {
                            let Some(proto_type) = operation_message_proto_type(output, self)
                            else {
                                continue;
                            };
                            (Some(proto_type), None, None, false)
                        } else if has_go_output_transform {
                            (
                                operation_message_proto_type(output, self),
                                None,
                                None,
                                false,
                            )
                        } else {
                            match operation_message_binding(
                                output,
                                &planned_op.name,
                                "output",
                                self,
                            )? {
                                Some((proto_type, conv))
                                    if conv.kind == GoConversionKind::ModelConverter =>
                                {
                                    self.mark_transfer_model(output);
                                    // The model decodes directly; the SDK
                                    // runs the transfer converter for us.
                                    let model_type = rendered_op
                                        .output_type
                                        .clone()
                                        .unwrap_or_else(|| output.model_name.clone());
                                    (Some(proto_type), Some(model_type), None, false)
                                }
                                Some((proto_type, conv)) => {
                                    // `result` is declared as a proto value;
                                    // converters take a pointer to the proto message.
                                    let from = (conv.from_proto)("&result", "");
                                    let returns_pointer = conv.from_proto_returns_pointer;
                                    (Some(proto_type), None, Some(from), returns_pointer)
                                }
                                None => continue,
                            }
                        }
                    }
                    PlannedOperationOutput::Resource { .. } => continue,
                    PlannedOperationOutput::None => (None, None, None, false),
                };

                rendered_op.wire_binding = Some(OperationBinding {
                    input_proto_type,
                    input_to_proto,
                    output_proto_type,
                    output_model_type,
                    output_from_proto,
                    output_returns_pointer,
                    resource_return,
                });
            }
        }
        Ok(())
    }
}

fn is_proto_generic_carrier(kind: &PlannedType) -> bool {
    let PlannedType::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(message))) =
        kind.validation_type()
    else {
        return false;
    };
    matches!(
        message.proto.full_name.as_str(),
        "temporal.api.common.v1.Payload" | "temporal.api.common.v1.Payloads"
    )
}

/// Renders an operation body using transfer converters where available,
/// with eager conversion for externally owned models and transformed results.
pub(in crate::generator) fn render_operation_body_proto(
    output: &mut String,
    service: &RenderedService<'_>,
    operation: &crate::generator::go::RenderedOperation<'_>,
    binding: &OperationBinding,
    package: &GoPackageContext,
    execution: OperationExecution,
) {
    if binding.requires_data_converter() {
        output.push_str("\tdc := ");
        output.push_str(&package.workflow_data_converter());
        output.push_str("(ctx)\n");
    }

    let input_arg = match binding.input_to_proto.as_deref() {
        Some(input_to_proto) => {
            output.push_str("\trequestProto, err := ");
            output.push_str(input_to_proto);
            output.push('\n');
            output.push_str("\tif err != nil {\n");
            output.push_str("\t\tresult, resultSettable := ");
            output.push_str(&package.new_future());
            output.push_str("(ctx)\n");
            output.push_str("\t\tresultSettable.SetError(err)\n");
            output.push_str("\t\treturn result\n");
            output.push_str("\t}\n");
            "requestProto"
        }
        None => "request",
    };
    render_operation_execution(output, service, operation, input_arg, package, execution);

    if let (Some(transform_expr), Some(transform_type)) = (
        operation.output_transform_expr.as_deref(),
        operation.output_transform_type.as_ref(),
    ) {
        render_operation_future_adapter(output, package, transform_type, false, |output| {
            if let Some(proto_value_type) = binding
                .output_proto_type
                .as_deref()
                .map(|value| value.trim_start_matches('*'))
            {
                output.push_str("\t\tvar result ");
                output.push_str(proto_value_type);
                output.push('\n');
                output.push_str("\t\tif err := fut.Get(ctx, &result); err != nil {\n");
            } else if let Some(raw_result_type) = &operation.raw_output_type {
                output.push_str("\t\tvar result ");
                output.push_str(raw_result_type);
                output.push('\n');
                output.push_str("\t\tif err := fut.Get(ctx, &result); err != nil {\n");
            } else {
                output.push_str("\t\tif err := fut.Get(ctx, nil); err != nil {\n");
            }
            output.push_str("\t\t\tresultSettable.SetError(err)\n");
            output.push_str("\t\t\treturn\n");
            output.push_str("\t\t}\n");
            output.push_str("\t\tvalue, err := ");
            output.push_str(transform_expr);
            output.push('\n');
            output.push_str("\t\tif err != nil {\n");
            output.push_str("\t\t\tresultSettable.SetError(err)\n");
            output.push_str("\t\t\treturn\n");
            output.push_str("\t\t}\n");
        });
    } else if let Some(model_type) = binding.output_model_type.as_deref() {
        // The response model implements `converter.ValueWithTransferTypeConverter`,
        // so the SDK decodes the proto payload and runs the transfer converter
        // before handing us the model.
        render_operation_future_adapter(output, package, model_type, false, |output| {
            output.push_str("\t\tvar value ");
            output.push_str(model_type);
            output.push('\n');
            output.push_str("\t\tif err := fut.Get(ctx, &value); err != nil {\n");
            output.push_str("\t\t\tresultSettable.SetError(err)\n");
            output.push_str("\t\t\treturn\n");
            output.push_str("\t\t}\n");
        });
    } else if let (Some(output_type), Some(proto_value_type), Some(from_proto)) = (
        operation.output_type.as_ref(),
        binding
            .output_proto_type
            .as_deref()
            .map(|value| value.trim_start_matches('*')),
        binding.output_from_proto.as_deref(),
    ) {
        render_operation_future_adapter(
            output,
            package,
            output_type,
            binding.output_returns_pointer,
            |output| {
                output.push_str("\t\tvar result ");
                output.push_str(proto_value_type);
                output.push('\n');
                output.push_str("\t\tif err := fut.Get(ctx, &result); err != nil {\n");
                output.push_str("\t\t\tresultSettable.SetError(err)\n");
                output.push_str("\t\t\treturn\n");
                output.push_str("\t\t}\n");
                output.push_str("\t\tvalue, err := ");
                output.push_str(from_proto);
                output.push('\n');
                output.push_str("\t\tif err != nil {\n");
                output.push_str("\t\t\tresultSettable.SetError(err)\n");
                output.push_str("\t\t\treturn\n");
                output.push_str("\t\t}\n");
            },
        );
    } else if let (Some(resource_return), Some(proto_value_type)) = (
        binding.resource_return.as_ref(),
        binding
            .output_proto_type
            .as_deref()
            .map(|value| value.trim_start_matches('*')),
    ) {
        render_operation_future_adapter(
            output,
            package,
            &go_declaration_name(&resource_return.resource_type_name),
            false,
            |output| {
                output.push_str("\t\tvar result ");
                output.push_str(proto_value_type);
                output.push('\n');
                output.push_str("\t\tif err := fut.Get(ctx, &result); err != nil {\n");
                output.push_str("\t\t\tresultSettable.SetError(err)\n");
                output.push_str("\t\t\treturn\n");
                output.push_str("\t\t}\n");
                for line in &resource_return.local_lines {
                    // The lines run in the future's goroutine, which sets the error.
                    if line.trim() == "return nil, err" {
                        let indent = &line[..line.len() - line.trim_start().len()];
                        output.push_str(&format!(
                            "\t\t{indent}resultSettable.SetError(err)\n\t\t{indent}return\n"
                        ));
                        continue;
                    }
                    output.push_str("\t\t");
                    output.push_str(line);
                    output.push('\n');
                }
                let mut resource = format!(
                    "{}(",
                    go_declaration_name(&format!("New{}", resource_return.resource_type_name))
                );
                for (index, initializer) in resource_return.field_initializers.iter().enumerate() {
                    if index > 0 {
                        resource.push_str(", ");
                    }
                    resource.push_str(&initializer.expr);
                }
                resource.push(')');
                output.push_str("\t\tvalue := ");
                match &resource_return.holder {
                    Some((type_name, resource_field, fields)) => {
                        output.push_str(&format!("{type_name}{{{resource_field}: {resource}"));
                        for (name, expr) in fields {
                            output.push_str(&format!(", {name}: {expr}"));
                        }
                        output.push('}');
                    }
                    None => output.push_str(&resource),
                }
                output.push('\n');
            },
        );
    } else {
        output.push_str("\treturn fut\n");
    }
}

/// Computes the backend binding for an operation message: the wire type
/// expression and the native<->wire conversion expressions. Returns `None`
/// when the message is not handled by this backend.
fn operation_message_binding(
    message: &PlannedMessageType,
    operation_name: &str,
    direction: &str,
    backend: &ModelBackend,
) -> Result<Option<(String, GoValueConversion)>> {
    let Some(proto_type) = backend.message_proto_type(message) else {
        return Ok(None);
    };
    let conversion = backend
        .wire_conversion(&PlannedValueType::Message(message.clone()), None)
        .ok_or_else(|| Error::UnsupportedProtoConversion {
            language: Language::Go,
            context: format!("operation `{operation_name}` {direction}"),
            reason: "message values have no Go proto conversion".to_string(),
        })?
        .map_err(|reason| Error::UnsupportedProtoConversion {
            language: Language::Go,
            context: format!("operation `{operation_name}` {direction}"),
            reason,
        })?;
    Ok(Some((proto_type, conversion)))
}

fn operation_message_proto_type(
    message: &PlannedMessageType,
    backend: &ModelBackend,
) -> Option<String> {
    backend.message_proto_type(message)
}

fn build_rendered_resource_return(
    service_name: &str,
    resource_return: &PlannedOperationResourceReturn,
    resource: &PlannedResource,
    api_plan: &PlannedSpec,
    backend: &ModelBackend,
    package: &GoPackageContext,
) -> Result<RenderedResourceReturn> {
    let mut local_lines = Vec::new();
    let mut field_initializers = Vec::new();
    let mut requires_data_converter = false;

    for binding in &resource_return.bindings {
        let field = resource
            .fields
            .iter()
            .find(|field| field.name == binding.field_name)
            .ok_or_else(|| Error::InvalidResource {
                service: service_name.to_string(),
                resource: resource_return.resource_type_name.clone(),
                reason: format!(
                    "resource-returning operation references unknown field `{}`",
                    binding.field_name
                ),
            })?;
        let (mut expr, constructor_needs_pointer_unpack) = match &binding.source {
            ResolvedResourceBindingSource::RequestField {
                field_name,
                proto_field_name: _,
                origin,
            } => {
                // Sourced request fields live on the generated model as
                // unexported fields (populated at the call site), so they read
                // the same way as public fields.
                if origin.as_ref().is_some_and(FieldPolicy::is_omitted) {
                    return Err(Error::UnsupportedProtoConversion {
                        language: Language::Go,
                        context: format!(
                            "resource return field `{}.{}`",
                            resource_return.resource_type_name, binding.field_name
                        ),
                        reason: format!(
                            "request field `{field_name}` is omitted from the generated model, \
                             so it cannot be read back when constructing the resource"
                        ),
                    });
                }
                (format!("request.{}", go_field_name(field_name)), true)
            }
            ResolvedResourceBindingSource::ResultField {
                proto_field_name, ..
            } => {
                let (lines, expr, uses_data_converter) = resource_return_proto_field_source(
                    field,
                    "result",
                    proto_field_name,
                    api_plan,
                    backend,
                    package,
                )
                .map_err(|reason| Error::UnsupportedProtoConversion {
                    language: Language::Go,
                    context: format!(
                        "resource return field `{}.{}`",
                        resource_return.resource_type_name, binding.field_name
                    ),
                    reason,
                })?;
                requires_data_converter |= uses_data_converter;
                local_lines.extend(lines);
                (expr, false)
            }
        };

        let field_kind = planned_field_kind(&field.kind, api_plan);
        let internal_type = resolve_resource_field_kind(&field_kind, field.optional, package);
        if constructor_needs_pointer_unpack
            && field.optional
            && public_default_punning_zero_for_field(&field_kind, &internal_type).is_some()
        {
            let value_type = internal_type.trim_start_matches('*');
            let constructor_value = format!(
                "{}ConstructorValue",
                resource_return_local_name(&field.name)
            );
            local_lines.push(format!("var {constructor_value} {value_type}"));
            local_lines.push(format!("if {expr} != nil {{"));
            local_lines.push(format!("\t{constructor_value} = *{expr}"));
            local_lines.push("}".to_string());
            expr = constructor_value;
        }

        field_initializers.push(RenderedResourceFieldInitializer { expr });
    }

    let holder = match &resource_return.holder {
        Some(holder) => {
            let record = api_plan
                .record(&holder.record_full_name)
                .expect("the plan has the holder record");
            let mut resource_field = String::new();
            let mut fields = Vec::new();
            for field in &holder.fields {
                if field.resource {
                    resource_field = go_field_name(&field.name);
                    continue;
                }
                let planned = &record.fields[&field.proto_name];
                let resource_field = PlannedResourceField {
                    name: field.name.clone(),
                    optional: !field.required,
                    kind: planned.field_type.clone(),
                    function: None,
                };
                let (lines, expr, uses_data_converter) = resource_return_proto_field_source(
                    &resource_field,
                    "result",
                    &field.proto_name,
                    api_plan,
                    backend,
                    package,
                )
                .map_err(|reason| Error::UnsupportedProtoConversion {
                    language: Language::Go,
                    context: format!("result record field `{}.{}`", holder.model_name, field.name),
                    reason,
                })?;
                requires_data_converter |= uses_data_converter;
                local_lines.extend(lines);
                // An optional scalar field of the record is a pointer, and the zero value
                // means unset, as in the record's model.
                let field_kind = planned_field_kind(&resource_field.kind, api_plan);
                let field_type = resolve_resource_field_kind(&field_kind, true, package);
                let expr = match public_default_punning_zero_for_field(&field_kind, &field_type) {
                    Some(zero) if !field.required => {
                        let local = format!("held{}", go_field_name(&field.name));
                        local_lines.push(format!("var {local} {field_type}"));
                        local_lines.push(format!("if value := {expr}; value != {zero} {{"));
                        local_lines.push(format!("\t{local} = &value"));
                        local_lines.push("}".to_string());
                        local
                    }
                    _ => expr,
                };
                fields.push((go_field_name(&field.name), expr));
            }
            Some((
                go_declaration_name(&holder.model_name),
                resource_field,
                fields,
            ))
        }
        None => None,
    };

    Ok(RenderedResourceReturn {
        resource_type_name: resource_return.resource_type_name.clone(),
        local_lines,
        field_initializers,
        requires_data_converter,
        holder,
    })
}

fn resource_return_proto_field_source(
    field: &PlannedResourceField,
    source: &str,
    proto_field_name: &str,
    api_plan: &PlannedSpec,
    backend: &ModelBackend,
    package: &GoPackageContext,
) -> GoConversionResult<(Vec<String>, String, bool)> {
    let local = resource_return_local_name(&field.name);
    let proto_field = go_proto_field_name(proto_field_name);
    let getter = format!("{source}.Get{proto_field}()");
    let field_kind = planned_field_kind(&field.kind, api_plan);
    let mut native_type = resolve_resource_field_kind(&field_kind, field.optional, package);
    if field.optional && public_default_punning_zero_for_field(&field_kind, &native_type).is_some()
    {
        native_type = native_type.trim_start_matches('*').to_string();
    }

    match &field_kind {
        PlannedFieldKind::Singular(value) => {
            let conversion = go_value_conversion(value, api_plan, backend, package, None)?;
            let (lines, expr) = resource_return_singular_proto_source(
                field,
                value,
                &conversion,
                &getter,
                &local,
                &native_type,
                "return nil, err",
            );
            Ok((lines, expr, conversion.fallible))
        }
        PlannedFieldKind::Repeated(value) => {
            let conversion = go_value_conversion(value, api_plan, backend, package, None)?;
            let converted = (conversion.from_proto)("item", "&converted");
            let mut lines = vec![
                format!("var {local} {native_type}"),
                format!("for _, item := range {getter} {{"),
            ];
            match conversion.kind {
                GoConversionKind::OverrideConverter => {
                    if !conversion.from_proto_returns_pointer {
                        if conversion.fallible {
                            lines.push(format!("\tconverted, err := {converted}"));
                            lines.push("\tif err != nil {".to_string());
                            lines.push("\t\treturn nil, err".to_string());
                            lines.push("\t}".to_string());
                            lines.push(format!("\t{local} = append({local}, converted)"));
                        } else {
                            lines.push(format!("\t{local} = append({local}, {converted})"));
                        }
                    } else {
                        if conversion.fallible {
                            lines.push(format!("\tconverted, err := {converted}"));
                            lines.push("\tif err != nil {".to_string());
                            lines.push("\t\treturn nil, err".to_string());
                            lines.push("\t}".to_string());
                            lines.push("\tif converted != nil {".to_string());
                        } else {
                            lines.push(format!(
                                "\tif converted := {converted}; converted != nil {{"
                            ));
                        }
                        lines.push(format!("\t\t{local} = append({local}, *converted)"));
                        lines.push("\t}".to_string());
                    }
                }
                _ => {
                    if conversion.fallible {
                        lines.extend(
                            conversion
                                .checked_from_proto_lines("item", "return nil, err")
                                .into_iter()
                                .map(|line| format!("\t{line}")),
                        );
                        lines.push(format!("\t{local} = append({local}, converted)"));
                    } else {
                        lines.push(format!("\t{local} = append({local}, {converted})"));
                    }
                }
            }
            lines.push("}".to_string());
            Ok((lines, local, conversion.fallible))
        }
        PlannedFieldKind::Map { key: _, value } => {
            let conversion = go_value_conversion(value, api_plan, backend, package, None)?;
            let converted = (conversion.from_proto)("v", "&converted");
            let mut lines = vec![
                format!("var {local} {native_type}"),
                format!("if len({getter}) > 0 {{"),
                format!("\t{local} = make({native_type}, len({getter}))"),
                format!("\tfor k, v := range {getter} {{"),
            ];
            match conversion.kind {
                GoConversionKind::OverrideConverter => {
                    if !conversion.from_proto_returns_pointer {
                        if conversion.fallible {
                            lines.push(format!("\t\tconverted, err := {converted}"));
                            lines.push("\t\tif err != nil {".to_string());
                            lines.push("\t\t\treturn nil, err".to_string());
                            lines.push("\t\t}".to_string());
                            lines.push(format!("\t\t{local}[k] = converted"));
                        } else {
                            lines.push(format!("\t\t{local}[k] = {converted}"));
                        }
                    } else {
                        if conversion.fallible {
                            lines.push(format!("\t\tconverted, err := {converted}"));
                            lines.push("\t\tif err != nil {".to_string());
                            lines.push("\t\t\treturn nil, err".to_string());
                            lines.push("\t\t}".to_string());
                            lines.push("\t\tif converted != nil {".to_string());
                        } else {
                            lines.push(format!(
                                "\t\tif converted := {converted}; converted != nil {{"
                            ));
                        }
                        lines.push(format!("\t\t\t{local}[k] = *converted"));
                        lines.push("\t\t}".to_string());
                    }
                }
                _ => {
                    if conversion.fallible {
                        lines.extend(
                            conversion
                                .checked_from_proto_lines("v", "return nil, err")
                                .into_iter()
                                .map(|line| format!("\t\t{line}")),
                        );
                        lines.push(format!("\t\t{local}[k] = converted"));
                    } else {
                        lines.push(format!("\t\t{local}[k] = {converted}"));
                    }
                }
            }
            lines.push("\t}".to_string());
            lines.push("}".to_string());
            Ok((lines, local, conversion.fallible))
        }
    }
}

fn resource_return_singular_proto_source(
    field: &PlannedResourceField,
    value: &PlannedValueType,
    conversion: &GoValueConversion,
    getter: &str,
    local: &str,
    native_type: &str,
    error_return: &str,
) -> (Vec<String>, String) {
    let converted = (conversion.from_proto)(getter, "&converted");
    let uses_pointer = field.optional && native_type.starts_with('*');

    if matches!(
        conversion.kind,
        GoConversionKind::Scalar | GoConversionKind::Enum
    ) && !uses_pointer
        && !conversion.fallible
    {
        return (Vec::new(), converted);
    }

    match conversion.kind {
        GoConversionKind::OverrideConverter => {
            if !conversion.from_proto_returns_pointer {
                if uses_pointer {
                    if conversion.fallible {
                        (
                            vec![
                                format!("converted, err := {converted}"),
                                "if err != nil {".to_string(),
                                format!("\t{error_return}"),
                                "}".to_string(),
                                format!("{local} := &converted"),
                            ],
                            local.to_string(),
                        )
                    } else {
                        (
                            vec![
                                format!("converted := {converted}"),
                                format!("{local} := &converted"),
                            ],
                            local.to_string(),
                        )
                    }
                } else if conversion.fallible {
                    (
                        vec![
                            format!("{local}, err := {converted}"),
                            "if err != nil {".to_string(),
                            format!("\t{error_return}"),
                            "}".to_string(),
                        ],
                        local.to_string(),
                    )
                } else {
                    (vec![format!("{local} := {converted}")], local.to_string())
                }
            } else if uses_pointer {
                if conversion.fallible {
                    (
                        vec![
                            format!("{local}, err := {converted}"),
                            "if err != nil {".to_string(),
                            format!("\t{error_return}"),
                            "}".to_string(),
                        ],
                        local.to_string(),
                    )
                } else {
                    (vec![format!("{local} := {converted}")], local.to_string())
                }
            } else {
                let mut lines = vec![format!("var {local} {native_type}")];
                if conversion.fallible {
                    lines.push(format!("converted, err := {converted}"));
                    lines.push("if err != nil {".to_string());
                    lines.push(format!("\t{error_return}"));
                    lines.push("}".to_string());
                    lines.push("if converted != nil {".to_string());
                } else {
                    lines.push(format!("if converted := {converted}; converted != nil {{"));
                }
                lines.push(format!("\t{local} = *converted"));
                lines.push("}".to_string());
                (lines, local.to_string())
            }
        }
        GoConversionKind::ModelConverter => {
            if uses_pointer {
                let value_local = format!("{local}Value");
                let call = (conversion.from_proto)(getter, &format!("&{value_local}"));
                let mut lines = vec![
                    format!("var {local} {native_type}"),
                    format!("if {getter} != nil {{"),
                    format!(
                        "\tvar {value_local} {}",
                        native_type.trim_start_matches('*')
                    ),
                    format!("\tif err := {call}; err != nil {{"),
                    format!("\t\t{error_return}"),
                    "\t}".to_string(),
                ];
                lines.push(format!("\t{local} = &{value_local}"));
                lines.push("}".to_string());
                (lines, local.to_string())
            } else {
                let call = (conversion.from_proto)(getter, &format!("&{local}"));
                (
                    vec![
                        format!("var {local} {native_type}"),
                        format!("if err := {call}; err != nil {{"),
                        format!("\t{error_return}"),
                        "}".to_string(),
                    ],
                    local.to_string(),
                )
            }
        }
        GoConversionKind::Scalar | GoConversionKind::Enum => {
            if uses_pointer {
                let value_local = format!("{local}Value");
                let zero = resource_return_zero_value_expr(value);
                (
                    vec![
                        format!("{value_local} := {converted}"),
                        format!("var {local} {native_type}"),
                        format!("if {value_local} != {zero} {{"),
                        format!("\t{local} = &{value_local}"),
                        "}".to_string(),
                    ],
                    local.to_string(),
                )
            } else {
                (vec![format!("{local} := {converted}")], local.to_string())
            }
        }
    }
}

fn resource_return_zero_value_expr(value: &PlannedValueType) -> &'static str {
    match value {
        PlannedValueType::Scalar(PlannedScalarType::Bool) => "false",
        PlannedValueType::Scalar(PlannedScalarType::String) => "\"\"",
        PlannedValueType::Scalar(PlannedScalarType::Bytes) => "nil",
        PlannedValueType::Scalar(_) | PlannedValueType::Enum(_) => "0",
        _ => "nil",
    }
}

fn resource_return_local_name(field_name: &str) -> String {
    go_unexported_name(&go_field_name(field_name))
}

/// Builds per-field conversion metadata for a proto-backed model, in field
/// declaration order (matching the rendered struct fields). Sourced fields are
/// appended last, matching the order the Go backend renders them in.
fn build_field_conversions(
    planned_model: &RecordSpec<PlannedFamily>,
    native_fields: &[RenderedField],
    api_plan: &PlannedSpec,
    backend: &ModelBackend,
    visibility: &GoVisibility,
) -> Result<Vec<RenderedFieldConversion>> {
    planned_model
        .model_fields()
        .chain(
            planned_model
                .sourced_fields()
                .map(|(name, field, _)| (name, field)),
        )
        .enumerate()
        .map(|(index, (field_name, field))| {
            if let Some(PlannedWireFieldBinding::VariantMembers { wire_name, members }) =
                &field.data.wire_binding
            {
                return build_oneof_conversion(
                    planned_model, field_name, field, (wire_name, members), api_plan, backend, visibility,
                );
            }
            if let Some(PlannedWireFieldBinding::Value { wire_name, wire_type }) =
                &field.data.wire_binding
                && matches!(field.field_type.validation_type(), PlannedType::TypeParameter(_))
                && is_proto_generic_carrier(wire_type)
            {
                let go_field = go_field_name(field_name);
                let proto_field = go_proto_field_name(wire_name);
                let pointee_type = native_fields[index].go_type.strip_prefix('*');
                let source = if pointee_type.is_some() {
                    format!("*m.{go_field}")
                } else {
                    format!("m.{go_field}")
                };
                let mut conversion = generic_carrier_conversion(
                    wire_type,
                    &source,
                    &format!("message.{proto_field} = converted"),
                    &format!("proto.Get{proto_field}()"),
                    &format!("out.{go_field}"),
                    pointee_type,
                    &format!("{}.{}", planned_model.name, go_field),
                    backend,
                );
                if field.required {
                    conversion.from_proto_lines.insert(0, format!(
                        "if proto.Get{proto_field}() == nil {{ return fmt.Errorf(\"missing required field {}.{go_field}\") }}",
                        planned_model.name,
                    ));
                }
                // Record fields share a function scope; isolate their temporary
                // variables. Oneof cases already have their own switch scope.
                let scope = if field.required {
                    "{".to_string()
                } else {
                    format!("if m.{go_field} != nil {{")
                };
                conversion.to_proto_lines = std::iter::once(scope)
                    .chain(conversion.to_proto_lines.into_iter().map(|line| format!("\t{line}")))
                    .chain(std::iter::once("}".to_string()))
                    .collect();
                return Ok(conversion);
            }
            let planned_field = planned_field(planned_model, field_name, field, api_plan);
            build_field_conversion(&planned_field, &native_fields[index], api_plan, backend)
                .map_err(|reason| Error::UnsupportedProtoConversion {
                    language: Language::Go,
                    context: format!(
                        "field `{}.{}`",
                        planned_model.name, planned_field.authored_name
                    ),
                    reason,
                })
        })
        .collect()
}

/// Generic values decode directly into their concrete Go destination. In ordinary
/// modules the callbacks are context-free; System Nexus callbacks use the SDK's
/// selected data converter instead.
///
/// Payload converters select by the exact Go type, so an optional `*T`
/// destination (`pointee_type` is `T`) decodes into a `T` and the caller passes
/// the dereferenced value as `source`.
#[allow(clippy::too_many_arguments)]
fn generic_carrier_conversion(
    wire_type: &PlannedType,
    source: &str,
    wire_assignment: &str,
    wire_source: &str,
    destination: &str,
    pointee_type: Option<&str>,
    context: &str,
    backend: &ModelBackend,
) -> RenderedFieldConversion {
    let dc = if crate::nexgen_config::current().system_nexus {
        "cfg.DataConverter".to_string()
    } else {
        backend.imports.borrow_mut().by_path.insert(
            "go.temporal.io/sdk/converter".to_string(),
            "converter".to_string(),
        );
        "converter.GetDefaultDataConverter()".to_string()
    };
    backend
        .imports
        .borrow_mut()
        .by_path
        .insert("fmt".to_string(), "fmt".to_string());
    let PlannedType::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(message))) =
        wire_type.validation_type()
    else {
        unreachable!("validated generic carrier")
    };
    let plural = message.proto.full_name.ends_with(".Payloads");
    let method = if plural { "Payloads" } else { "Payload" };
    let to_proto_lines = vec![
        format!("converted, err := {dc}.To{method}({source})"),
        "if err != nil { return nil, err }".to_string(),
        format!(
            "if converted == nil {{ return nil, fmt.Errorf(\"missing required field {context}\") }}"
        ),
        wire_assignment.to_string(),
    ];
    let mut from_proto_lines = vec![format!("if {wire_source} != nil {{")];
    if plural {
        from_proto_lines.push(format!(
            "\tif len({wire_source}.GetPayloads()) > 1 {{ return fmt.Errorf(\"field {context} expected one payload, got %d\", len({wire_source}.GetPayloads())) }}"
        ));
    }
    if let Some(pointee_type) = pointee_type {
        from_proto_lines.extend([
            format!("\tvar decoded {pointee_type}"),
            format!("\tif err := {dc}.From{method}({wire_source}, &decoded); err != nil {{ return err }}"),
            format!("\t{destination} = &decoded"),
        ]);
    } else {
        from_proto_lines.push(format!(
            "\tif err := {dc}.From{method}({wire_source}, &{destination}); err != nil {{ return err }}"
        ));
    }
    from_proto_lines.push("}".to_string());
    RenderedFieldConversion {
        to_proto_lines,
        from_proto_lines,
        uses_system_nexus_context: crate::nexgen_config::current().system_nexus,
    }
}

fn build_oneof_conversion(
    record: &RecordSpec<PlannedFamily>,
    field_name: &str,
    field: &crate::spec::RecordFieldSpec<PlannedFamily>,
    (wire_name, members): (&str, &[crate::planning::PlannedWireVariantMember]),
    api_plan: &PlannedSpec,
    backend: &ModelBackend,
    visibility: &GoVisibility,
) -> Result<RenderedFieldConversion> {
    let PlannedType::Variant(reference) = field.field_type.without_option().validation_type()
    else {
        unreachable!("validated oneof variant")
    };
    let variant = api_plan
        .variant(&reference.full_name)
        .expect("planned variant");
    let parameters = api_plan.variant_type_parameters(&variant.full_name);
    let arguments = if parameters.is_empty() {
        String::new()
    } else {
        format!(
            "[{}]",
            parameters
                .iter()
                .map(|usage| usage.parameter.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let proto = backend
        .proto_type(record.data.proto.as_ref().expect("proto-backed record"))
        .expect("Go proto package");
    let go_field = go_field_name(field_name);
    let wire_field = go_proto_field_name(wire_name);
    let context = format!("{}.{go_field}", record.name);
    backend
        .imports
        .borrow_mut()
        .by_path
        .insert("fmt".to_string(), "fmt".to_string());
    let mut to = vec![format!("switch value := m.{go_field}.(type) {{")];
    let mut from = vec![format!("switch value := proto.Get{wire_field}().(type) {{")];
    let mut uses_system_nexus_context = false;
    for member in members {
        let case = variant
            .cases
            .iter()
            .find(|case| case.wire_name == member.wire_name)
            .expect("validated oneof case");
        let case_name =
            visibility.rewrite_go_expr(&format!("{}{}", variant.name, go_field_name(&case.name)));
        let case_type = format!("{case_name}{arguments}");
        let member_field = go_proto_field_name(&member.wire_name);
        let wrapper = format!("{proto}_{member_field}");
        from.push(format!("case *{wrapper}:"));
        from.push(format!(
            "\tif value == nil {{ return fmt.Errorf(\"missing required field {context}\") }}"
        ));
        from.push(format!("\tvar model {case_type}"));
        let payload = case.payload.as_ref().expect("oneof payload");
        let conversion = if matches!(payload.validation_type(), PlannedType::TypeParameter(_))
            && is_proto_generic_carrier(&member.wire_type)
        {
            generic_carrier_conversion(
                &member.wire_type,
                "value.Value",
                &format!("message.{wire_field} = &{wrapper}{{{member_field}: converted}}"),
                &format!("value.{member_field}"),
                "model.Value",
                None,
                &context,
                backend,
            )
        } else {
            let kind = planned_field_kind(payload, api_plan);
            let PlannedFieldKind::Singular(value_type) = kind else {
                unreachable!("singular oneof member")
            };
            let value = go_value_conversion(
                &value_type,
                api_plan,
                backend,
                &backend.package,
                Some("cfg"),
            )
            .map_err(|reason| Error::UnsupportedProtoConversion {
                language: Language::Go,
                context: context.clone(),
                reason,
            })?;
            let arg = if value.to_proto_takes_pointer {
                "&value.Value"
            } else {
                "value.Value"
            };
            let call = (value.to_proto)(arg);
            let to_lines = if value.fallible {
                vec![
                    format!("converted, err := {call}"),
                    "if err != nil { return nil, err }".to_string(),
                ]
            } else {
                vec![format!("converted := {call}")]
            };
            let wire_source = format!("value.{member_field}");
            let from_lines = if value.kind == GoConversionKind::ModelConverter {
                vec![format!(
                    "if err := {}; err != nil {{ return err }}",
                    (value.from_proto)(&wire_source, "&model.Value")
                )]
            } else {
                let call = (value.from_proto)(&wire_source, "");
                let mut lines = if value.fallible {
                    vec![
                        format!("converted, err := {call}"),
                        "if err != nil { return err }".to_string(),
                    ]
                } else {
                    vec![format!("converted := {call}")]
                };
                lines.push(if value.from_proto_returns_pointer {
                    "if converted != nil { model.Value = *converted }".to_string()
                } else {
                    "model.Value = converted".to_string()
                });
                lines
            };
            RenderedFieldConversion {
                to_proto_lines: to_lines,
                from_proto_lines: from_lines,
                uses_system_nexus_context: value.uses_system_nexus_context,
            }
        };
        uses_system_nexus_context |= conversion.uses_system_nexus_context;
        let generic = is_proto_generic_carrier(&member.wire_type)
            && matches!(payload.validation_type(), PlannedType::TypeParameter(_));
        let mut to_case_lines = conversion.to_proto_lines;
        if !generic {
            if matches!(
                member.wire_type.validation_type(),
                PlannedType::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(_)))
            ) {
                to_case_lines.push(format!("if converted == nil {{ return nil, fmt.Errorf(\"missing required field {context}\") }}"));
            }
            to_case_lines.push(format!(
                "message.{wire_field} = &{wrapper}{{{member_field}: converted}}"
            ));
        }
        // Separate cases keep the switch variable concrete in both arms. Go
        // permits the same field access for values and non-nil pointers.
        for pointer in [false, true] {
            let prefix = if pointer { "*" } else { "" };
            to.push(format!("case {prefix}{case_type}:"));
            if pointer {
                to.push(format!("\tif value == nil {{ return nil, fmt.Errorf(\"missing required field {context}\") }}"));
            }
            to.extend(to_case_lines.iter().map(|line| format!("\t{line}")));
        }
        if matches!(
            member.wire_type.validation_type(),
            PlannedType::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(_)))
        ) {
            from.push(format!("\tif value.{member_field} == nil {{ return fmt.Errorf(\"missing required field {context}\") }}"));
        }
        from.extend(
            conversion
                .from_proto_lines
                .into_iter()
                .map(|line| format!("\t{line}")),
        );
        from.push(format!("\tout.{go_field} = model"));
    }
    to.push("case nil:".to_string());
    from.push("case nil:".to_string());
    if field.required {
        to.push(format!(
            "\treturn nil, fmt.Errorf(\"missing required field {context}\")"
        ));
        from.push(format!(
            "\treturn fmt.Errorf(\"missing required field {context}\")"
        ));
    }
    to.extend([
        "default:".to_string(),
        format!("\treturn nil, fmt.Errorf(\"invalid oneof field {context}: %T\", value)"),
        "}".to_string(),
    ]);
    from.extend([
        "default:".to_string(),
        format!("\treturn fmt.Errorf(\"invalid oneof field {context}: %T\", value)"),
        "}".to_string(),
    ]);
    Ok(RenderedFieldConversion {
        to_proto_lines: to,
        from_proto_lines: from,
        uses_system_nexus_context,
    })
}

fn build_field_conversion(
    field: &crate::generator::go::PlannedField,
    native_field: &RenderedField,
    api_plan: &PlannedSpec,
    backend: &ModelBackend,
) -> GoConversionResult<RenderedFieldConversion> {
    let proto_field = go_proto_field_name(&field.proto_name);
    let go_field = go_field_name(&field.authored_name);
    let receiver = format!("m.{go_field}");
    let native_go_type = &native_field.go_type;

    match &field.kind {
        PlannedFieldKind::Singular(value) => {
            let conversion =
                go_value_conversion(value, api_plan, backend, &backend.package, Some("cfg"))?;
            let field_is_pointer = native_go_type.starts_with('*');
            let flattened_type = field
                .flattened_annotation_override
                .as_ref()
                .and_then(|annotation| annotation.value());
            // Payload converters accept any; pass the pointed-to API value,
            // and preserve nil as an absent payload rather than encoding it.
            let to_lines = if let Some(zero) = &native_field.default_punning_zero {
                let lines = singular_to_proto_lines(
                    &conversion,
                    &receiver,
                    &proto_field,
                    false,
                    "return nil, err",
                );
                std::iter::once(format!("if {receiver} != {zero} {{"))
                    .chain(lines.into_iter().map(|line| format!("\t{line}")))
                    .chain(std::iter::once("}".to_string()))
                    .collect()
            } else if flattened_type.is_some() && field_is_pointer {
                let lines = singular_to_proto_lines(
                    &conversion,
                    &format!("(*{receiver})"),
                    &proto_field,
                    false,
                    "return nil, err",
                );
                std::iter::once(format!("if {receiver} != nil {{"))
                    .chain(lines.into_iter().map(|line| format!("\t{line}")))
                    .chain(std::iter::once("}".to_string()))
                    .collect()
            } else {
                singular_to_proto_lines(
                    &conversion,
                    &receiver,
                    &proto_field,
                    field_is_pointer,
                    "return nil, err",
                )
            };
            let mut from_lines = singular_from_proto_lines(
                &conversion,
                &proto_field,
                &go_field,
                field_is_pointer,
                "return err",
            );
            if flattened_type.is_some() && !conversion.from_proto_returns_pointer {
                let decoded_type = if field_is_pointer {
                    native_go_type.trim_start_matches('*')
                } else {
                    native_go_type
                };
                from_lines = vec![
                    format!("if proto.Get{proto_field}() != nil {{"),
                    format!(
                        "\tconverted, err := {}",
                        (conversion.from_proto)(&format!("proto.Get{proto_field}()"), "")
                    ),
                    "\tif err != nil {".to_string(),
                    "\t\treturn err".to_string(),
                    "\t}".to_string(),
                    format!("\ttyped, ok := converted.({decoded_type})"),
                    "\tif !ok {".to_string(),
                    format!(
                        "\t\treturn fmt.Errorf(\"nexgen decoded field {go_field} has unexpected type %T\", converted)"
                    ),
                    "\t}".to_string(),
                    format!(
                        "\tout.{go_field} = {}typed",
                        if field_is_pointer { "&" } else { "" }
                    ),
                    "}".to_string(),
                ];
            }
            Ok(RenderedFieldConversion {
                to_proto_lines: to_lines,
                from_proto_lines: from_lines,
                uses_system_nexus_context: conversion.uses_system_nexus_context,
            })
        }
        PlannedFieldKind::Repeated(value) => {
            let conversion =
                go_value_conversion(value, api_plan, backend, &backend.package, Some("cfg"))?;
            let to_lines =
                repeated_to_proto_lines(&conversion, &receiver, &proto_field, "return nil, err");
            let from_lines =
                repeated_from_proto_lines(&conversion, &proto_field, &go_field, "return err");
            Ok(RenderedFieldConversion {
                to_proto_lines: to_lines,
                from_proto_lines: from_lines,
                uses_system_nexus_context: conversion.uses_system_nexus_context,
            })
        }
        PlannedFieldKind::Map { key, value } => {
            let conversion =
                go_value_conversion(value, api_plan, backend, &backend.package, Some("cfg"))?;
            let key_type = backend
                .value_proto_type(key)
                .map_err(|reason| format!("map key: {reason}"))?;
            let value_type = backend
                .value_proto_type(value)
                .map_err(|reason| format!("map value: {reason}"))?;
            let proto_map_type = format!("map[{key_type}]{value_type}");
            let to_lines = map_to_proto_lines(
                &conversion,
                &proto_map_type,
                &receiver,
                &proto_field,
                "return nil, err",
            );
            let from_lines = map_from_proto_lines(
                &conversion,
                native_go_type,
                &proto_field,
                &go_field,
                "return err",
            );
            Ok(RenderedFieldConversion {
                to_proto_lines: to_lines,
                from_proto_lines: from_lines,
                uses_system_nexus_context: conversion.uses_system_nexus_context,
            })
        }
    }
}

/// Renders the transfer-type converter for a model used as a top-level Nexus
/// operation input or output.
///
/// The converter tells the Temporal Go SDK how to turn the model into its proto
/// transfer value *inside* the payload converter, rather than in generated code
/// before the call. This matters because the model's user-payload fields
/// (workflow args, signal args, memo) must be encoded by the converter the SDK
/// has selected for the operation, not by the caller's.
///
/// A model whose conversions do not take the System Nexus context gets an
/// ordinary converter. Thus it converts outside a System Nexus conversion, for
/// example as the result of a Nexus handler.
fn render_model_transfer_type_converter(
    output: &mut String,
    model: &RenderedModel,
    uses_context: bool,
    package: &GoPackageContext,
) {
    let (model_ident, _) = split_go_type_decl_name(&model.name);
    let base = go_unexported_name(model_ident);
    let arguments = model_type_arguments(model);
    let from_proto_fn = format!("{base}FromProto{arguments}");
    let to_proto_fn = format!("{base}ToProto{arguments}");

    let new_converter = package.new_transfer_type_converter(uses_context);
    let converter_type = package.transfer_type_converter_type();

    // A value receiver opts in both `T` and `*T`. The SDK caches the returned
    // converter by model type, so no generated package-level cache is needed.
    output.push('\n');
    output.push_str(&format!(
        "func ({model_ident}{arguments}) TransferTypeConverter() ({converter_type}, error) {{\n"
    ));
    output.push_str(&format!("\treturn {new_converter}(\n"));
    output.push_str(&format!("\t\t{to_proto_fn},\n\t\t{from_proto_fn},\n"));
    output.push_str("\t)\n}\n");
}

/// `ToProto` lines for a singular field.
///
/// `field_is_pointer` indicates whether the native struct field is rendered as
/// a pointer (an optional field). The generated code bridges the pointer/value
/// mismatch with the converter while delegating all nil handling either to a
/// guard here or to the converter's nil passthrough.
fn singular_to_proto_lines(
    conversion: &GoValueConversion,
    receiver: &str,
    proto_field: &str,
    field_is_pointer: bool,
    error_return: &str,
) -> Vec<String> {
    let assign = |converted: &str| format!("message.{proto_field} = {converted}");
    let checked_assign = |call: String| {
        vec![
            "{".to_string(),
            format!("\tconverted, err := {call}"),
            "\tif err != nil {".to_string(),
            format!("\t\t{error_return}"),
            "\t}".to_string(),
            format!("\t{}", assign("converted")),
            "}".to_string(),
        ]
    };
    match conversion.kind {
        GoConversionKind::OverrideConverter => {
            let arg = if conversion.to_proto_takes_pointer {
                if field_is_pointer {
                    receiver.to_string()
                } else {
                    format!("&{receiver}")
                }
            } else {
                receiver.to_string()
            };
            let converted = (conversion.to_proto)(&arg);
            if conversion.fallible {
                checked_assign(converted)
            } else {
                vec![assign(&converted)]
            }
        }
        GoConversionKind::Scalar | GoConversionKind::Enum | GoConversionKind::ModelConverter => {
            if field_is_pointer {
                let arg = if conversion.to_proto_takes_pointer {
                    receiver.to_string()
                } else {
                    format!("(*{receiver})")
                };
                let converted = (conversion.to_proto)(&arg);
                let mut lines = if conversion.fallible {
                    vec![
                        format!("if {receiver} != nil {{"),
                        format!("\tconverted, err := {converted}"),
                        "\tif err != nil {".to_string(),
                        format!("\t\t{error_return}"),
                        "\t}".to_string(),
                        format!("\t{}", assign("converted")),
                    ]
                } else {
                    vec![
                        format!("if {receiver} != nil {{"),
                        format!("\t{}", assign(&converted)),
                    ]
                };
                lines.push("}".to_string());
                lines
            } else {
                let arg = if conversion.to_proto_takes_pointer {
                    format!("&{receiver}")
                } else {
                    receiver.to_string()
                };
                let converted = (conversion.to_proto)(&arg);
                if conversion.fallible {
                    checked_assign(converted)
                } else {
                    vec![assign(&converted)]
                }
            }
        }
    }
}

/// `FromProto` lines for a singular field, assigning into `out.<go_field>`.
fn singular_from_proto_lines(
    conversion: &GoValueConversion,
    proto_field: &str,
    go_field: &str,
    field_is_pointer: bool,
    error_return: &str,
) -> Vec<String> {
    let getter = format!("proto.Get{proto_field}()");
    match conversion.kind {
        GoConversionKind::OverrideConverter => {
            let converted = (conversion.from_proto)(&getter, "");
            if !conversion.from_proto_returns_pointer {
                if conversion.fallible {
                    vec![
                        "{".to_string(),
                        format!("\tconverted, err := {converted}"),
                        "\tif err != nil {".to_string(),
                        format!("\t\t{error_return}"),
                        "\t}".to_string(),
                        if field_is_pointer {
                            format!("\tout.{go_field} = &converted")
                        } else {
                            format!("\tout.{go_field} = converted")
                        },
                        "}".to_string(),
                    ]
                } else {
                    if field_is_pointer {
                        vec![
                            "{".to_string(),
                            format!("\tconverted := {converted}"),
                            format!("\tout.{go_field} = &converted"),
                            "}".to_string(),
                        ]
                    } else {
                        vec![format!("out.{go_field} = {converted}")]
                    }
                }
            } else if field_is_pointer {
                if conversion.fallible {
                    vec![
                        "{".to_string(),
                        format!("\tconverted, err := {converted}"),
                        "\tif err != nil {".to_string(),
                        format!("\t\t{error_return}"),
                        "\t}".to_string(),
                        format!("\tout.{go_field} = converted"),
                        "}".to_string(),
                    ]
                } else {
                    vec![format!("out.{go_field} = {converted}")]
                }
            } else if conversion.fallible {
                vec![
                    "{".to_string(),
                    format!("\tconverted, err := {converted}"),
                    "\tif err != nil {".to_string(),
                    format!("\t\t{error_return}"),
                    "\t}".to_string(),
                    "\tif converted != nil {".to_string(),
                    format!("\t\tout.{go_field} = *converted"),
                    "\t}".to_string(),
                    "}".to_string(),
                ]
            } else {
                vec![
                    format!("if converted := {converted}; converted != nil {{"),
                    format!("\tout.{go_field} = *converted"),
                    "}".to_string(),
                ]
            }
        }
        GoConversionKind::ModelConverter => {
            if field_is_pointer {
                let native_type = conversion.decoded_model_type.as_ref().unwrap();
                let call = (conversion.from_proto)(&getter, &format!("out.{go_field}"));
                vec![
                    format!("if {getter} != nil {{"),
                    format!("\tout.{go_field} = new({native_type})"),
                    format!("\tif err := {call}; err != nil {{"),
                    format!("\t\t{error_return}"),
                    "\t}".to_string(),
                    "}".to_string(),
                ]
            } else {
                let call = (conversion.from_proto)(&getter, &format!("&out.{go_field}"));
                vec![
                    format!("if err := {call}; err != nil {{"),
                    format!("\t{error_return}"),
                    "}".to_string(),
                ]
            }
        }
        GoConversionKind::Scalar | GoConversionKind::Enum => {
            let converted = (conversion.from_proto)(&getter, "");
            if field_is_pointer {
                vec![
                    "{".to_string(),
                    format!("\tconverted := {converted}"),
                    format!("\tout.{go_field} = &converted"),
                    "}".to_string(),
                ]
            } else {
                vec![format!("out.{go_field} = {converted}")]
            }
        }
    }
}

/// `ToProto` lines for a repeated field.
fn repeated_to_proto_lines(
    conversion: &GoValueConversion,
    receiver: &str,
    proto_field: &str,
    error_return: &str,
) -> Vec<String> {
    let converted = if conversion.to_proto_takes_pointer {
        (conversion.to_proto)("&item")
    } else {
        (conversion.to_proto)("item")
    };
    let mut lines = vec![format!("for _, item := range {receiver} {{")];
    if conversion.fallible {
        lines.push(format!("\tconverted, err := {converted}"));
        lines.push("\tif err != nil {".to_string());
        lines.push(format!("\t\t{error_return}"));
        lines.push("\t}".to_string());
        lines.push(format!(
            "\tmessage.{proto_field} = append(message.{proto_field}, converted)"
        ));
    } else {
        lines.push(format!(
            "\tmessage.{proto_field} = append(message.{proto_field}, {converted})"
        ));
    }
    lines.push("}".to_string());
    lines
}

/// `FromProto` lines for a repeated field.
fn repeated_from_proto_lines(
    conversion: &GoValueConversion,
    proto_field: &str,
    go_field: &str,
    error_return: &str,
) -> Vec<String> {
    let converted = (conversion.from_proto)("item", "&converted");
    let mut lines = vec![format!("for _, item := range proto.Get{proto_field}() {{")];
    if conversion.kind == GoConversionKind::OverrideConverter
        && conversion.from_proto_returns_pointer
        && conversion.fallible
    {
        lines.push(format!("\tconverted, err := {converted}"));
        lines.push("\tif err != nil {".to_string());
        lines.push(format!("\t\t{error_return}"));
        lines.push("\t}".to_string());
        lines.push("\tif converted != nil {".to_string());
        lines.push(format!(
            "\t\tout.{go_field} = append(out.{go_field}, *converted)"
        ));
        lines.push("\t}".to_string());
    } else if conversion.kind == GoConversionKind::OverrideConverter
        && conversion.from_proto_returns_pointer
    {
        lines.push(format!(
            "\tif converted := {converted}; converted != nil {{"
        ));
        lines.push(format!(
            "\t\tout.{go_field} = append(out.{go_field}, *converted)"
        ));
        lines.push("\t}".to_string());
    } else if conversion.fallible {
        lines.extend(
            conversion
                .checked_from_proto_lines("item", error_return)
                .into_iter()
                .map(|line| format!("\t{line}")),
        );
        lines.push(format!(
            "\tout.{go_field} = append(out.{go_field}, converted)"
        ));
    } else {
        lines.push(format!(
            "\tout.{go_field} = append(out.{go_field}, {converted})"
        ));
    }
    lines.push("}".to_string());
    lines
}

/// `ToProto` lines for a map field. `proto_map_type` is the Go type expression
/// of the proto struct's map field (e.g. `map[string]string`).
fn map_to_proto_lines(
    conversion: &GoValueConversion,
    proto_map_type: &str,
    receiver: &str,
    proto_field: &str,
    error_return: &str,
) -> Vec<String> {
    let converted = if conversion.to_proto_takes_pointer {
        (conversion.to_proto)("&v")
    } else {
        (conversion.to_proto)("v")
    };
    let mut lines = vec![
        format!("if len({receiver}) > 0 {{"),
        format!("\tmessage.{proto_field} = make({proto_map_type}, len({receiver}))"),
        format!("\tfor k, v := range {receiver} {{"),
    ];
    if conversion.fallible {
        lines.push(format!("\t\tconverted, err := {converted}"));
        lines.push("\t\tif err != nil {".to_string());
        lines.push(format!("\t\t\t{error_return}"));
        lines.push("\t\t}".to_string());
        lines.push(format!("\t\tmessage.{proto_field}[k] = converted"));
    } else {
        lines.push(format!("\t\tmessage.{proto_field}[k] = {converted}"));
    }
    lines.push("\t}".to_string());
    lines.push("}".to_string());
    lines
}

/// `FromProto` lines for a map field. `native_map_type` is the Go type
/// expression of the native struct's map field (e.g. `map[string]string`).
fn map_from_proto_lines(
    conversion: &GoValueConversion,
    native_map_type: &str,
    proto_field: &str,
    go_field: &str,
    error_return: &str,
) -> Vec<String> {
    let getter = format!("proto.Get{proto_field}()");
    let converted = (conversion.from_proto)("v", "&converted");
    let mut lines = vec![
        format!("if len({getter}) > 0 {{"),
        format!("\tout.{go_field} = make({native_map_type}, len({getter}))"),
        format!("\tfor k, v := range {getter} {{"),
    ];
    match conversion.kind {
        GoConversionKind::OverrideConverter => {
            if !conversion.from_proto_returns_pointer {
                if conversion.fallible {
                    lines.push(format!("\t\tconverted, err := {converted}"));
                    lines.push("\t\tif err != nil {".to_string());
                    lines.push(format!("\t\t\t{error_return}"));
                    lines.push("\t\t}".to_string());
                    lines.push(format!("\t\tout.{go_field}[k] = converted"));
                } else {
                    lines.push(format!("\t\tout.{go_field}[k] = {converted}"));
                }
            } else {
                if conversion.fallible {
                    lines.push(format!("\t\tconverted, err := {converted}"));
                    lines.push("\t\tif err != nil {".to_string());
                    lines.push(format!("\t\t\t{error_return}"));
                    lines.push("\t\t}".to_string());
                    lines.push("\t\tif converted != nil {".to_string());
                } else {
                    lines.push(format!(
                        "\t\tif converted := {converted}; converted != nil {{"
                    ));
                }
                lines.push(format!("\t\t\tout.{go_field}[k] = *converted"));
                lines.push("\t\t}".to_string());
            }
        }
        _ => {
            if conversion.fallible {
                lines.extend(
                    conversion
                        .checked_from_proto_lines("v", error_return)
                        .into_iter()
                        .map(|line| format!("\t\t{line}")),
                );
                lines.push(format!("\t\tout.{go_field}[k] = converted"));
            } else {
                lines.push(format!("\t\tout.{go_field}[k] = {converted}"));
            }
        }
    }
    lines.push("\t}".to_string());
    lines.push("}".to_string());
    lines
}

fn model_type_arguments(model: &RenderedModel) -> String {
    if model.type_parameters.is_empty() {
        String::new()
    } else {
        format!("[{}]", model.type_parameters.join(", "))
    }
}

/// Renders the unexported conversion functions for a proto-backed model. They
/// take the System Nexus context `cfg` only if `uses_context` is true.
fn render_model_converters(
    output: &mut String,
    model: &RenderedModel,
    wire: &RenderedModelWire,
    uses_context: bool,
    package: &GoPackageContext,
) {
    let proto_value_type = wire.proto_type.trim_start_matches('*');
    let (model_ident, declaration) = split_go_type_decl_name(&model.name);
    let base = go_unexported_name(model_ident);
    let model_type = format!("{model_ident}{}", model_type_arguments(model));

    output.push('\n');
    output.push_str("func ");
    output.push_str(&base);
    output.push_str("ToProto");
    output.push_str(declaration);
    output.push('(');
    if uses_context {
        output.push_str("cfg *");
        output.push_str(&package.system_nexus_context_type());
        output.push_str(", ");
    }
    output.push_str("m *");
    output.push_str(&model_type);
    output.push_str(") (");
    output.push_str(&wire.proto_type);
    output.push_str(", error) {\n");
    output.push_str("\tmessage := &");
    output.push_str(proto_value_type);
    output.push_str("{}\n");
    for conversion in &wire.field_conversions {
        for line in &conversion.to_proto_lines {
            output.push('\t');
            output.push_str(line);
            output.push('\n');
        }
    }
    output.push_str("\treturn message, nil\n");
    output.push_str("}\n");

    output.push('\n');
    output.push_str("func ");
    output.push_str(&base);
    output.push_str("FromProto");
    output.push_str(declaration);
    output.push('(');
    if uses_context {
        output.push_str("cfg *");
        output.push_str(&package.system_nexus_context_type());
        output.push_str(", ");
    }
    output.push_str("proto ");
    output.push_str(&wire.proto_type);
    output.push_str(", out *");
    output.push_str(&model_type);
    output.push_str(") error {\n");
    output.push_str("\t*out = ");
    output.push_str(&model_type);
    output.push_str("{}\n");
    for conversion in &wire.field_conversions {
        for line in &conversion.from_proto_lines {
            output.push('\t');
            output.push_str(line);
            output.push('\n');
        }
    }
    output.push_str("\treturn nil\n");
    output.push_str("}\n");
}
