use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use indexmap::IndexMap;

use crate::language::Language;
use crate::nexgen_config::GenerationTarget;

#[derive(Debug, Clone, PartialEq)]
pub struct ApiSpec<F: TypeFamily = AuthoredFamily> {
    pub module_path: ModulePath,
    pub data: F::SpecData,
    pub version: String,
    pub services: Vec<ServiceSpec<F>>,
    /// The authored scope that owns this input's models when it defines no
    /// services, such as an operation-free WIT interface. Backends use it to
    /// name generated output that would otherwise be named after a service.
    pub model_scope: Option<ModelScopeSpec<F>>,
    pub types: BTreeMap<String, TypeDeclEntry<F>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelScopeSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub namespace: F::Text,
    pub facade: F::Text,
}

impl<F: TypeFamily> ModelScopeSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> ModelScopeSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        ModelScopeSpec {
            name: self.name,
            namespace: map.map_text(self.namespace),
            facade: map.map_text(self.facade),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModulePath(pub Vec<String>);

impl ModulePath {
    pub fn child(&self, segment: impl Into<String>) -> Self {
        let mut segments = self.0.clone();
        segments.push(segment.into());
        Self(segments)
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn to_path_buf(&self) -> PathBuf {
        self.0.iter().collect()
    }

    pub fn as_module_key(&self) -> String {
        self.0.join("/")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Symbol {
    name: String,
    module_path: Option<ModulePath>,
    local_name: String,
}

impl Symbol {
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        Self {
            name: value.clone(),
            module_path: None,
            local_name: value,
        }
    }

    pub fn qualified(
        module_path: ModulePath,
        name: impl Into<String>,
        local_name: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            module_path: Some(module_path),
            local_name: local_name.into(),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.name
    }

    pub fn local_name(&self) -> &str {
        &self.local_name
    }

    pub fn module_path(&self) -> Option<&ModulePath> {
        self.module_path.as_ref()
    }
}

impl AsRef<str> for Symbol {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::fmt::Display for Symbol {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.name.fmt(formatter)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceTypeSpec<F: TypeFamily = AuthoredFamily> {
    pub name: Symbol,
    pub wire_type: Option<ExternalTypeSpec<F>>,
    /// The named type alias through which this resource is referenced.
    ///
    /// A resource return is lowered into its wire-facing result model. Keeping
    /// the alias here lets that model retain its authored name and be shared
    /// by every operation that returns the same alias.
    pub alias: Option<DeclaredTypeName>,
}

pub type AuthoredResourceType = ResourceTypeSpec<AuthoredFamily>;
pub(crate) type SelectedResourceType = ResourceTypeSpec<SelectedFamily>;

impl<F: TypeFamily> ResourceTypeSpec<F> {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: Symbol::new(name),
            wire_type: None,
            alias: None,
        }
    }

    pub fn as_str(&self) -> &str {
        self.name.as_str()
    }

    pub(crate) fn map_names_with<G: TypeFamily, M: ApiSpecTransform<F, G>>(
        self,
        map: &mut M,
    ) -> ResourceTypeSpec<G> {
        ResourceTypeSpec {
            name: self.name,
            wire_type: self
                .wire_type
                .map(|wire_type| wire_type.map_names_with(map)),
            alias: self.alias,
        }
    }
}

/// The authored and canonical names of a declared type.
///
/// `name` is used for generated code while `full_name` is the stable identity
/// used to correlate references to the declaration.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeclaredTypeName {
    pub name: String,
    pub full_name: String,
}

impl<F: TypeFamily> AsRef<str> for ResourceTypeSpec<F> {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl<F: TypeFamily> std::fmt::Display for ResourceTypeSpec<F> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.name.fmt(formatter)
    }
}

pub trait TypeFamily {
    type Origin: std::fmt::Debug + Clone + PartialEq;
    type SpecData: std::fmt::Debug + Clone + PartialEq;
    type Record: std::fmt::Debug + Clone + PartialEq;
    type Enum: std::fmt::Debug + Clone + PartialEq;
    type Flags: std::fmt::Debug + Clone + PartialEq;
    type Variant: std::fmt::Debug + Clone + PartialEq;
    type Resource: std::fmt::Debug + Clone + PartialEq;
    type Proto: std::fmt::Debug + Clone + PartialEq;
    type Json: std::fmt::Debug + Clone + PartialEq;
    type Alias: std::fmt::Debug + Clone + PartialEq;
    type ServiceData: std::fmt::Debug + Clone + PartialEq;
    type RecordData: std::fmt::Debug + Clone + PartialEq;
    type ResourceData: std::fmt::Debug + Clone + PartialEq;
    type OperationData: std::fmt::Debug + Clone + PartialEq;
    type FieldData: std::fmt::Debug + Clone + PartialEq;
    type Text: TextSpec;
}

/// Structural text operations shared by authored and selected API-spec stages.
/// Language selection belongs to authored text, not this family-neutral trait.
pub trait TextSpec: std::fmt::Debug + Clone + PartialEq {
    fn is_empty(&self) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthoredFamily;

impl TypeFamily for AuthoredFamily {
    type Origin = LanguageFieldPolicies;
    type SpecData = ();
    type Record = Symbol;
    type Enum = Symbol;
    type Flags = Symbol;
    type Variant = Symbol;
    type Resource = AuthoredResourceType;
    type Proto = Symbol;
    type Json = JsonModelSpec<Symbol>;
    type Alias = Symbol;
    type ServiceData = ();
    type RecordData = ();
    type ResourceData = ();
    type OperationData = ();
    type FieldData = ();
    type Text = LanguageStringSpec;
}

/// Name family after target-language selection. It preserves the `ApiSpec<F>`
/// shape while making per-language maps unrepresentable in selected IR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SelectedFamily;

impl TypeFamily for SelectedFamily {
    type Origin = Option<FieldPolicy>;
    type SpecData = ();
    type Record = Symbol;
    type Enum = Symbol;
    type Flags = Symbol;
    type Variant = Symbol;
    type Resource = SelectedResourceType;
    type Proto = Symbol;
    type Json = JsonModelSpec<Symbol>;
    type Alias = Symbol;
    type ServiceData = ();
    type RecordData = ();
    type ResourceData = ();
    type OperationData = ();
    type FieldData = ();
    type Text = SelectedTextSpec;
}

/// Maps one structural `ApiSpec` family into another.
///
/// This is intentionally broader than names: a family transform also maps the
/// pass-specific data attached to specs, declarations, operations, and fields.
pub trait ApiSpecTransform<From: TypeFamily, To: TypeFamily> {
    fn map_origin(&mut self, origin: From::Origin) -> To::Origin;
    fn map_spec_data(&mut self, data: From::SpecData) -> To::SpecData;
    fn map_record(&mut self, name: From::Record) -> To::Record;
    fn map_enum(&mut self, name: From::Enum) -> To::Enum;
    fn map_flags(&mut self, name: From::Flags) -> To::Flags;
    fn map_variant(&mut self, name: From::Variant) -> To::Variant;
    fn map_resource(&mut self, name: From::Resource) -> To::Resource;
    fn map_proto(&mut self, name: From::Proto) -> To::Proto;
    fn map_json(&mut self, name: From::Json) -> To::Json;
    fn map_alias(&mut self, name: From::Alias) -> To::Alias;
    fn map_service_data(&mut self, name: &str, data: From::ServiceData) -> To::ServiceData;
    fn map_record_data(&mut self, full_name: &str, data: From::RecordData) -> To::RecordData;
    fn map_resource_data(&mut self, name: &str, data: From::ResourceData) -> To::ResourceData;
    fn map_operation_data(&mut self, name: &str, data: From::OperationData) -> To::OperationData;
    fn map_field_data(
        &mut self,
        record_full_name: &str,
        field_name: &str,
        data: From::FieldData,
    ) -> To::FieldData;
    fn map_text(&mut self, text: From::Text) -> To::Text;

    /// Map descriptor text while preserving structure unless a pass explicitly
    /// normalizes the descriptor for its output family.
    fn map_function_type_descriptor(
        &mut self,
        descriptor: FunctionTypeDescriptorSpec<From>,
    ) -> Option<FunctionTypeDescriptorSpec<To>> {
        Some(FunctionTypeDescriptorSpec {
            value_type: self.map_text(descriptor.value_type),
            args_type: self.map_text(descriptor.args_type),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LanguageImportSpec {
    pub language: Language,
    pub reference: String,
    pub module: String,
    pub name: Option<String>,
    pub type_only: bool,
    pub import_style: LanguageImportStyle,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum LanguageImportStyle {
    Module,
    Namespace,
    Named,
}

pub type AuthoredApiSpec = ApiSpec<AuthoredFamily>;
pub type AuthoredTypeSpec = TypeSpec<AuthoredFamily>;

impl<F: TypeFamily> ApiSpec<F> {
    /// Returns the authored namespace text of the first service or, for an
    /// input without services, of its model scope.
    pub fn primary_namespace(&self) -> Option<&F::Text> {
        self.services
            .first()
            .map(|service| &service.namespace)
            .or_else(|| self.model_scope.as_ref().map(|scope| &scope.namespace))
    }

    /// Returns the facade namespace text of the first service or model scope.
    pub fn primary_facade(&self) -> Option<&F::Text> {
        self.services
            .first()
            .map(|service| &service.facade)
            .or_else(|| self.model_scope.as_ref().map(|scope| &scope.facade))
    }

    pub fn external_type_binding(&self, type_name: &str) -> Option<&ExternalTypeBindingSpec<F>> {
        match self.types.get(type_name.trim_start_matches('.')) {
            Some(TypeDeclEntry {
                declaration: TypeDeclSpec::External(binding),
                ..
            }) => Some(binding),
            _ => None,
        }
    }

    pub fn external_types(&self) -> impl Iterator<Item = (&str, &ExternalTypeBindingSpec<F>)> {
        self.types
            .iter()
            .filter_map(|(name, entry)| match &entry.declaration {
                TypeDeclSpec::External(binding) => Some((name.as_str(), binding)),
                _ => None,
            })
    }

    pub fn records(&self) -> impl Iterator<Item = (&str, &RecordSpec<F>)> {
        self.types
            .iter()
            .filter_map(|(name, entry)| match &entry.declaration {
                TypeDeclSpec::Record(record) => Some((name.as_str(), record)),
                _ => None,
            })
    }

    pub fn record(&self, name: &str) -> Option<&RecordSpec<F>> {
        match self.types.get(name) {
            Some(TypeDeclEntry {
                declaration: TypeDeclSpec::Record(record),
                ..
            }) => Some(record),
            _ => None,
        }
    }

    pub fn enums(&self) -> impl Iterator<Item = (&str, &EnumSpec<F>)> {
        self.types
            .iter()
            .filter_map(|(name, entry)| match &entry.declaration {
                TypeDeclSpec::Enum(enumeration) => Some((name.as_str(), enumeration)),
                _ => None,
            })
    }

    pub fn enum_decl(&self, name: &str) -> Option<&EnumSpec<F>> {
        match self.types.get(name) {
            Some(TypeDeclEntry {
                declaration: TypeDeclSpec::Enum(enumeration),
                ..
            }) => Some(enumeration),
            _ => None,
        }
    }

    pub fn flags(&self) -> impl Iterator<Item = (&str, &FlagsSpec<F>)> {
        self.types
            .iter()
            .filter_map(|(name, entry)| match &entry.declaration {
                TypeDeclSpec::Flags(flags) => Some((name.as_str(), flags)),
                _ => None,
            })
    }

    pub fn flags_decl(&self, name: &str) -> Option<&FlagsSpec<F>> {
        match self.types.get(name) {
            Some(TypeDeclEntry {
                declaration: TypeDeclSpec::Flags(flags),
                ..
            }) => Some(flags),
            _ => None,
        }
    }

    pub fn variants(&self) -> impl Iterator<Item = (&str, &VariantSpec<F>)> {
        self.types
            .iter()
            .filter_map(|(name, entry)| match &entry.declaration {
                TypeDeclSpec::Variant(variant) => Some((name.as_str(), variant)),
                _ => None,
            })
    }

    pub fn variant(&self, name: &str) -> Option<&VariantSpec<F>> {
        match self.types.get(name) {
            Some(TypeDeclEntry {
                declaration: TypeDeclSpec::Variant(variant),
                ..
            }) => Some(variant),
            _ => None,
        }
    }

    pub fn map_names<G, M>(self, mut map: M) -> ApiSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        self.map_names_with(&mut map)
    }

    fn map_names_with<G, M>(self, map: &mut M) -> ApiSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        ApiSpec {
            module_path: self.module_path,
            data: map.map_spec_data(self.data),
            version: self.version,
            services: self
                .services
                .into_iter()
                .map(|service| service.map_names_with(map))
                .collect(),
            model_scope: self.model_scope.map(|scope| scope.map_names_with(map)),
            types: self
                .types
                .into_iter()
                .map(|(name, entry)| (name, entry.map_names_with(map)))
                .collect(),
        }
    }
}

impl<F> ApiSpec<F>
where
    F: TypeFamily,
    F::Proto: AsRef<str>,
{
    pub fn enum_for_proto(&self, proto_name: &str) -> Option<&EnumSpec<F>> {
        let proto_name = proto_name.trim_start_matches('.');
        self.enums()
            .map(|(_, enumeration)| enumeration)
            .find(|enumeration| {
                matches!(
                    enumeration.source.as_ref().and_then(ExternalTypeSourceSpec::proto_type),
                    Some(source_proto) if source_proto.as_ref() == proto_name
                )
            })
    }

    pub fn record_for_proto(&self, proto_name: &str) -> Option<&RecordSpec<F>> {
        let proto_name = proto_name.trim_start_matches('.');
        self.types.values().find_map(|entry| {
            let TypeDeclSpec::Record(record) = &entry.declaration else {
                return None;
            };
            matches!(
                record.source.as_ref().and_then(ExternalTypeSourceSpec::proto_type),
                Some(source_proto)
                    if source_proto.as_ref() == proto_name
            )
            .then_some(record)
        })
    }
}

/// Which module, if any, is responsible for emitting a declaration.
///
/// Reachability needs all three states. WIT produces one unscoped spec, so that
/// spec emits every reachable declaration. JSON Schema produces one spec per
/// input file: a declaration is either owned by that file and emitted there, or
/// foreign and imported from the file that owns it. In particular, a JSON
/// service file may own no types at all while still referencing foreign types;
/// treating that case as unscoped would emit duplicate declarations in the
/// service module.
///
/// [`Unscoped`]: ModuleExport::Unscoped
/// [`Owned`]: ModuleExport::Owned
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ModuleExport {
    /// No input module owns the declaration, so the containing spec must emit
    /// it when reachable. This preserves front ends such as WIT that build one
    /// spec without assigning declarations to source modules.
    #[default]
    Unscoped,
    /// The containing spec's input module declares the type, so it both seeds
    /// reachability and is the one module allowed to emit the declaration.
    Owned,
    /// Another input module owns the declaration. Keeping the declaration here
    /// lets planning follow references to it, while this distinct state keeps a
    /// module that owns no types from looking unscoped and re-emitting it.
    Foreign,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeDeclEntry<F: TypeFamily = AuthoredFamily> {
    pub declaration: TypeDeclSpec<F>,
    /// Whether this declaration is a public root of its containing module.
    pub(crate) module_export: ModuleExport,
}

impl<F: TypeFamily> TypeDeclEntry<F> {
    pub fn new(declaration: TypeDeclSpec<F>) -> Self {
        Self {
            declaration,
            module_export: ModuleExport::Unscoped,
        }
    }

    pub(crate) fn module_export(declaration: TypeDeclSpec<F>) -> Self {
        Self {
            declaration,
            module_export: ModuleExport::Owned,
        }
    }

    /// A declaration this spec references but another module emits.
    pub(crate) fn foreign(declaration: TypeDeclSpec<F>) -> Self {
        Self {
            declaration,
            module_export: ModuleExport::Foreign,
        }
    }

    /// Whether this module declares the type (as opposed to importing it, or
    /// belonging to a front end that does not scope by module).
    pub(crate) fn is_module_export(&self) -> bool {
        self.module_export == ModuleExport::Owned
    }

    fn map_names_with<G, M>(self, map: &mut M) -> TypeDeclEntry<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        TypeDeclEntry {
            declaration: self.declaration.map_names_with(map),
            module_export: self.module_export,
        }
    }
}

impl<F: TypeFamily> From<TypeDeclSpec<F>> for TypeDeclEntry<F> {
    fn from(declaration: TypeDeclSpec<F>) -> Self {
        Self::new(declaration)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeDeclSpec<F: TypeFamily = AuthoredFamily> {
    External(ExternalTypeBindingSpec<F>),
    Record(RecordSpec<F>),
    Enum(EnumSpec<F>),
    Flags(FlagsSpec<F>),
    Variant(VariantSpec<F>),
}

impl<F: TypeFamily> TypeDeclSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> TypeDeclSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        match self {
            TypeDeclSpec::External(binding) => TypeDeclSpec::External(binding.map_names_with(map)),
            TypeDeclSpec::Record(record) => TypeDeclSpec::Record(record.map_names_with(map)),
            TypeDeclSpec::Enum(enumeration) => TypeDeclSpec::Enum(enumeration.map_names_with(map)),
            TypeDeclSpec::Flags(flags) => TypeDeclSpec::Flags(flags.map_names_with(map)),
            TypeDeclSpec::Variant(variant) => TypeDeclSpec::Variant(variant.map_names_with(map)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServiceSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    /// A per-language verbatim override of the emitted service code identifier
    /// (`x-<lang>-name` on a JSON-schema `services:` entry). Empty for a language
    /// with no override, in which case the identifier is derived as usual. Never
    /// affects `wire_name`.
    pub code_name: F::Text,
    pub wire_name: String,
    pub doc: F::Text,
    pub namespace: F::Text,
    pub facade: F::Text,
    pub operations_class: F::Text,
    pub endpoint: Option<String>,
    pub experimental: bool,
    /// Whether the authored service is deprecated. Parsers carry this
    /// language-neutral annotation through planning; each backend chooses the
    /// target-idiomatic marker and documentation syntax.
    pub deprecated: bool,
    pub delay_load_temporalio_workflow: bool,
    pub operations: Vec<OperationSpec<F>>,
    pub resources: Vec<ResourceSpec<F>>,
    pub data: F::ServiceData,
}

impl<F: TypeFamily> ServiceSpec<F> {
    pub fn operation(&self, name: &str) -> Option<&OperationSpec<F>> {
        self.operations
            .iter()
            .find(|operation| operation.name == name)
    }

    pub fn resource(&self, name: &str) -> Option<&ResourceSpec<F>> {
        self.resources.iter().find(|resource| resource.name == name)
    }

    fn map_names_with<G, M>(self, map: &mut M) -> ServiceSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        let data = map.map_service_data(&self.name, self.data);
        ServiceSpec {
            name: self.name,
            code_name: map.map_text(self.code_name),
            wire_name: self.wire_name,
            doc: map.map_text(self.doc),
            namespace: map.map_text(self.namespace),
            facade: map.map_text(self.facade),
            operations_class: map.map_text(self.operations_class),
            endpoint: self.endpoint,
            experimental: self.experimental,
            deprecated: self.deprecated,
            delay_load_temporalio_workflow: self.delay_load_temporalio_workflow,
            operations: self
                .operations
                .into_iter()
                .map(|operation| operation.map_names_with(map))
                .collect(),
            resources: self
                .resources
                .into_iter()
                .map(|resource| resource.map_names_with(map))
                .collect(),
            data,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    /// A per-language verbatim override of the emitted operation code identifier
    /// (`x-<lang>-name` on a JSON-schema `operations:` entry). Empty for a
    /// language with no override, in which case the identifier is derived as
    /// usual. Never affects `wire_name`.
    pub code_name: F::Text,
    pub wire_name: String,
    pub experimental: bool,
    /// Whether the authored operation is deprecated. This is annotation
    /// metadata only and has no effect on binding or wire behavior.
    pub deprecated: bool,
    pub doc: F::Text,
    pub return_doc: F::Text,
    pub input: Option<TypeSpec<F>>,
    pub output: Option<TypeSpec<F>>,
    pub output_transform: Option<OperationOutputTransformSpec<F>>,
    pub serialization_context: F::Text,
    pub storage_target: F::Text,
    /// Input record field key that receives outbound context headers.
    pub context_propagation_header: F::Text,
    /// The `@nexus.poll` settings. None when the operation has no poll.
    pub poll: Option<OperationPollSpec<F>>,
    /// Targets whose public top-level operation function `@nexus.api-omit` suppresses. The
    /// operation stays registered, in the service, and bindable by resource methods. Empty
    /// keeps the function on every target.
    pub api_omitted: BTreeSet<GenerationTarget>,
    /// Set by `@nexus.impl` on the function, with disjoint targets.
    pub implementations: Vec<OperationImplementationSpec<F>>,
    pub data: F::OperationData,
}

/// The function calls its operation hook, and this support function implements the hook at the end
/// of the interceptor chain. The hook returns the operation output, so the function wraps it as it
/// would wrap a Nexus result.
#[derive(Debug, Clone, PartialEq)]
pub struct OperationImplementationSpec<F: TypeFamily = AuthoredFamily> {
    /// A language with no function keeps the generated Nexus call.
    pub function: F::Text,
    pub targets: Vec<GenerationTarget>,
    pub sync: bool,
    /// The client function and its hook take the RPC options.
    pub rpc_options: bool,
}

impl<F: TypeFamily> OperationSpec<F> {
    pub fn input_type(&self) -> Option<&TypeSpec<F>> {
        self.input.as_ref()
    }

    pub fn output_type(&self) -> Option<&TypeSpec<F>> {
        self.output.as_ref()
    }

    pub fn output_transform(&self) -> Option<&OperationOutputTransformSpec<F>> {
        self.output_transform.as_ref()
    }

    fn map_names_with<G, M>(self, map: &mut M) -> OperationSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        let data = map.map_operation_data(&self.name, self.data);
        OperationSpec {
            name: self.name,
            code_name: map.map_text(self.code_name),
            wire_name: self.wire_name,
            experimental: self.experimental,
            deprecated: self.deprecated,
            doc: map.map_text(self.doc),
            return_doc: map.map_text(self.return_doc),
            input: self.input.map(|input| input.map_names_with(map)),
            output: self.output.map(|output| output.map_names_with(map)),
            output_transform: self
                .output_transform
                .map(|transform| transform.map_names_with(map)),
            serialization_context: map.map_text(self.serialization_context),
            storage_target: map.map_text(self.storage_target),
            context_propagation_header: map.map_text(self.context_propagation_header),
            poll: self.poll.map(|poll| poll.map_names_with(map)),
            api_omitted: self.api_omitted,
            implementations: self
                .implementations
                .into_iter()
                .map(|implementation| OperationImplementationSpec {
                    function: map.map_text(implementation.function),
                    targets: implementation.targets,
                    sync: implementation.sync,
                    rpc_options: implementation.rpc_options,
                })
                .collect(),
            data,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub doc: F::Text,
    pub fields: Vec<ResourceFieldSpec<F>>,
    pub methods: Vec<ResourceMethodSpec<F>>,
    /// Set by `@nexus.close` to the method the end of an `async with` block calls. One per
    /// resource, so it lives here and not as a flag on each method.
    pub close: Option<String>,
    pub data: F::ResourceData,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceFieldSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub optional: bool,
    pub field_type: TypeSpec<F>,
    pub function: Option<FunctionFieldSpec<F>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceMethodSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub doc: F::Text,
    pub params: Vec<ResourceFieldSpec<F>>,
    pub result: Option<ResourceResultSpec<F>>,
    pub operation_name: Option<String>,
    /// Set by `@nexus.varargs` to the name of its list parameter.
    pub varargs: Option<String>,
    /// Targets whose resource class leaves this method out, from `@nexus.api-omit`. The bound
    /// operation stays in the service and in every other target.
    pub api_omitted: BTreeSet<GenerationTarget>,
    /// Set by `@nexus.impl`, with disjoint targets.
    pub implementations: Vec<MethodImplementationSpec<F>>,
}

/// The method calls its operation hook, and this support function implements the hook at the end of
/// the interceptor chain.
#[derive(Debug, Clone, PartialEq)]
pub struct MethodImplementationSpec<F: TypeFamily = AuthoredFamily> {
    /// A language with no function keeps the generated Nexus call.
    pub function: F::Text,
    pub targets: Vec<GenerationTarget>,
    /// The method and its hook are synchronous.
    pub sync: bool,
    /// The client method and its hook take the RPC options.
    pub rpc_options: bool,
    /// None returns nothing.
    pub returns: Option<ResourceResultSpec<F>>,
    /// The method returns an iterator of the items in this list field of the operation output.
    /// Mutually exclusive with `returns`.
    pub returns_items: F::Text,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceResultSpec<F: TypeFamily = AuthoredFamily> {
    pub result_type: TypeSpec<F>,
}

impl<F: TypeFamily> ResourceSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> ResourceSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        let data = map.map_resource_data(&self.name, self.data);
        ResourceSpec {
            name: self.name,
            doc: map.map_text(self.doc),
            fields: self
                .fields
                .into_iter()
                .map(|field| field.map_names_with(map))
                .collect(),
            methods: self
                .methods
                .into_iter()
                .map(|method| method.map_names_with(map))
                .collect(),
            close: self.close,
            data,
        }
    }
}

impl<F: TypeFamily> ResourceFieldSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> ResourceFieldSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        ResourceFieldSpec {
            name: self.name,
            optional: self.optional,
            field_type: self.field_type.map_names_with(map),
            function: self.function.map(|function| function.map_names_with(map)),
        }
    }
}

impl<F: TypeFamily> ResourceMethodSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> ResourceMethodSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        ResourceMethodSpec {
            name: self.name,
            doc: map.map_text(self.doc),
            params: self
                .params
                .into_iter()
                .map(|param| param.map_names_with(map))
                .collect(),
            result: self.result.map(|result| result.map_names_with(map)),
            operation_name: self.operation_name,
            varargs: self.varargs,
            api_omitted: self.api_omitted,
            implementations: self
                .implementations
                .into_iter()
                .map(|implementation| MethodImplementationSpec {
                    function: map.map_text(implementation.function),
                    targets: implementation.targets,
                    sync: implementation.sync,
                    rpc_options: implementation.rpc_options,
                    returns: implementation
                        .returns
                        .map(|returns| returns.map_names_with(map)),
                    returns_items: map.map_text(implementation.returns_items),
                })
                .collect(),
        }
    }
}

impl<F: TypeFamily> ResourceResultSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> ResourceResultSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        ResourceResultSpec {
            result_type: self.result_type.map_names_with(map),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub full_name: String,
    pub doc: F::Text,
    pub source: Option<ExternalTypeSourceSpec<F>>,
    pub experimental: bool,
    pub flatten_in_api: bool,
    /// Explicit generic dependencies, including parameters not used by any field.
    pub declared_type_parameters: Vec<TypeParameterSpec>,
    pub fields: IndexMap<String, RecordFieldSpec<F>>,
    pub data: F::RecordData,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordFieldSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub doc: Option<F::Text>,
    pub annotation: Option<F::Text>,
    pub flattened_annotation: Option<F::Text>,
    pub field_type: TypeSpec<F>,
    pub required: bool,
    pub origin: F::Origin,
    /// Set by `@nexus.flatten-in-api` on the field.
    pub flatten_in_api: bool,
    pub function: Option<FunctionFieldSpec<F>>,
    pub merge_from_function: Option<FunctionMergeSpec>,
    pub data: F::FieldData,
}

/// Merge a field's explicit value with metadata obtained from another callable field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionMergeSpec {
    pub function: String,
    pub helper: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldOrigin {
    /// Supplied by the caller; also the fallback for missing target entries.
    Parameter,
    /// Retained in the shared model, but absent from this target's convenience API.
    Omitted,
    /// Supplied by the caller, or initialized from the expression when absent.
    Default(FieldExpression),
    /// Initialized by the API rather than supplied by the caller.
    Source(FieldExpression),
}

/// Model omission is independent of the target-specific convenience API policy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldPolicy {
    /// Removes the field from generated models and wire conversion for all targets.
    pub omitted: bool,
    pub origin: BTreeMap<GenerationTarget, FieldOrigin>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldExpression {
    pub value: String,
    pub import: Option<String>,
}

/// Field-policy alternatives retained until language selection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageFieldPolicies {
    pub default: Option<FieldPolicy>,
    pub by_language: BTreeMap<Language, FieldPolicy>,
}

impl LanguageFieldPolicies {
    pub fn for_language(&self, language: Language) -> Option<&FieldPolicy> {
        self.by_language.get(&language).or(self.default.as_ref())
    }

    pub fn is_omitted(&self) -> bool {
        self.default.as_ref().is_some_and(FieldPolicy::is_omitted)
    }
}

impl FieldPolicy {
    /// Missing target entries represent ordinary caller-supplied parameters.
    pub fn origin_for(&self, target: GenerationTarget) -> &FieldOrigin {
        self.origin.get(&target).unwrap_or(&FieldOrigin::Parameter)
    }

    pub fn is_omitted(&self) -> bool {
        self.omitted
    }

    pub fn source_for(&self, target: GenerationTarget) -> Option<&str> {
        match self.origin_for(target) {
            FieldOrigin::Source(expression) => Some(expression.value.as_str()),
            _ => None,
        }
    }

    pub fn source_expressions(&self) -> BTreeMap<GenerationTarget, &FieldExpression> {
        self.origin
            .iter()
            .filter_map(|(&target, origin)| match origin {
                FieldOrigin::Source(expression) => Some((target, expression)),
                _ => None,
            })
            .collect()
    }

    pub fn is_sourced(&self) -> bool {
        self.origin
            .values()
            .any(|origin| matches!(origin, FieldOrigin::Source(_)))
    }

    pub fn api_omitted_for(&self, target: GenerationTarget) -> bool {
        matches!(self.origin_for(target), FieldOrigin::Omitted)
    }

    pub fn has_api_omission(&self) -> bool {
        self.origin
            .values()
            .any(|origin| matches!(origin, FieldOrigin::Omitted))
    }

    pub fn default_for(&self, target: GenerationTarget) -> Option<&str> {
        match self.origin_for(target) {
            FieldOrigin::Default(expression) => Some(expression.value.as_str()),
            _ => None,
        }
    }

    pub fn has_default(&self) -> bool {
        self.origin
            .values()
            .any(|origin| matches!(origin, FieldOrigin::Default(_)))
    }

    pub fn can_initialize(&self) -> bool {
        self.has_default() || self.is_sourced()
    }
}

#[cfg(test)]
mod field_policy_tests {
    use super::*;

    #[test]
    fn missing_targets_are_parameters_without_materializing_entries() {
        let policy = FieldPolicy::default();
        for target in [GenerationTarget::Workflow, GenerationTarget::Client] {
            assert_eq!(policy.origin_for(target), &FieldOrigin::Parameter);
            assert_eq!(policy.source_for(target), None);
            assert_eq!(policy.default_for(target), None);
            assert!(!policy.api_omitted_for(target));
        }
        assert!(policy.origin.is_empty());
        assert!(!policy.is_omitted());
        assert!(!policy.can_initialize());
    }

    #[test]
    fn model_omission_is_independent_of_api_omission() {
        let policy = FieldPolicy {
            omitted: true,
            ..Default::default()
        };
        assert!(policy.is_omitted());
        assert!(!policy.api_omitted_for(GenerationTarget::Workflow));

        let policy = FieldPolicy {
            origin: BTreeMap::from([(GenerationTarget::Workflow, FieldOrigin::Omitted)]),
            ..Default::default()
        };
        assert!(!policy.is_omitted());
        assert!(policy.api_omitted_for(GenerationTarget::Workflow));
        assert_eq!(
            policy.origin_for(GenerationTarget::Client),
            &FieldOrigin::Parameter
        );
        assert!(!policy.can_initialize());
    }

    #[test]
    fn expression_accessors_select_only_the_requested_origin() {
        let source = FieldExpression {
            value: "workflow_source()".to_string(),
            import: None,
        };
        let default = FieldExpression {
            value: "client_default".to_string(),
            import: Some("client_defaults".to_string()),
        };
        let policy = FieldPolicy {
            origin: BTreeMap::from([
                (
                    GenerationTarget::Workflow,
                    FieldOrigin::Source(source.clone()),
                ),
                (
                    GenerationTarget::Client,
                    FieldOrigin::Default(default.clone()),
                ),
            ]),
            ..Default::default()
        };
        assert_eq!(
            policy.source_for(GenerationTarget::Workflow),
            Some(source.value.as_str())
        );
        assert_eq!(policy.source_for(GenerationTarget::Client), None);
        assert_eq!(
            policy.default_for(GenerationTarget::Client),
            Some(default.value.as_str())
        );
        assert_eq!(policy.default_for(GenerationTarget::Workflow), None);
        assert_eq!(
            policy.origin_for(GenerationTarget::Client),
            &FieldOrigin::Default(default)
        );
        assert_eq!(
            policy.source_expressions(),
            BTreeMap::from([(GenerationTarget::Workflow, &source)])
        );
        assert!(policy.is_sourced());
        assert!(policy.has_default());
        assert!(policy.can_initialize());
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub full_name: String,
    pub values: Vec<EnumValueSpec>,
    pub source: Option<ExternalTypeSourceSpec<F>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumValueSpec {
    pub wire_name: String,
    pub name: String,
    pub number: i32,
    /// Marked with `@nexus.fallback`, so an unknown proto number decodes as this case.
    pub fallback: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlagsSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub full_name: String,
    pub flags: Vec<FlagSpec>,
    pub source: Option<ExternalTypeSourceSpec<F>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagSpec {
    pub name: String,
    pub bit: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VariantSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub full_name: String,
    pub doc: F::Text,
    pub experimental: bool,
    pub cases: Vec<VariantCaseSpec<F>>,
    pub source: Option<ExternalVariantSourceSpec<F>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VariantCaseSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub wire_name: String,
    pub doc: F::Text,
    pub payload: Option<TypeSpec<F>>,
}

impl<F: TypeFamily> RecordSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> RecordSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        let full_name = self.full_name;
        let data = map.map_record_data(&full_name, self.data);
        RecordSpec {
            name: self.name,
            full_name: full_name.clone(),
            doc: map.map_text(self.doc),
            source: self.source.map(|source| source.map_names_with(map)),
            experimental: self.experimental,
            flatten_in_api: self.flatten_in_api,
            declared_type_parameters: self.declared_type_parameters,
            fields: self
                .fields
                .into_iter()
                .map(|(name, field)| {
                    let field = field.map_names_with(&full_name, &name, map);
                    (name, field)
                })
                .collect(),
            data,
        }
    }

    pub fn doc(&self) -> &F::Text {
        &self.doc
    }

    pub fn public_fields(&self) -> impl Iterator<Item = (&str, &RecordFieldSpec<F>)>
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.fields
            .iter()
            .filter(|(_, field)| {
                !field.origin.as_ref().is_some_and(|policy| {
                    policy.is_omitted() || policy.is_sourced() || policy.has_api_omission()
                })
            })
            .map(|(name, field)| (name.as_str(), field))
    }

    /// Caller-supplied convenience fields for one API. This is a view of the
    /// authored policy; it never changes the shared model's field metadata.
    pub fn api_fields(
        &self,
        target: GenerationTarget,
    ) -> impl Iterator<Item = (&str, &RecordFieldSpec<F>)>
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.fields
            .iter()
            .filter(move |(_, field)| {
                !field.origin.as_ref().is_some_and(FieldPolicy::is_omitted)
                    && !field.api_omitted_for(target)
                    && field.source_for(target).is_none()
            })
            .map(|(name, field)| (name.as_str(), field))
    }

    pub fn sources_for(
        &self,
        target: GenerationTarget,
    ) -> impl Iterator<Item = (&str, &RecordFieldSpec<F>, &str)>
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.fields.iter().filter_map(move |(name, field)| {
            field
                .source_for(target)
                .map(|source| (name.as_str(), field, source))
        })
    }

    /// Fields represented by the generated model, including fields hidden from
    /// operation convenience APIs and excluding sourced fields.
    pub fn model_fields(&self) -> impl Iterator<Item = (&str, &RecordFieldSpec<F>)>
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.fields
            .iter()
            .filter(|(_, field)| {
                !field
                    .origin
                    .as_ref()
                    .is_some_and(|policy| policy.is_omitted() || policy.is_sourced())
            })
            .map(|(name, field)| (name.as_str(), field))
    }

    pub fn sourced_fields(
        &self,
    ) -> impl Iterator<
        Item = (
            &str,
            &RecordFieldSpec<F>,
            BTreeMap<GenerationTarget, &FieldExpression>,
        ),
    >
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.fields.iter().filter_map(|(name, field)| {
            field
                .origin
                .as_ref()
                .filter(|policy| policy.is_sourced())
                .map(FieldPolicy::source_expressions)
                .map(|expressions| (name.as_str(), field, expressions))
        })
    }

    pub fn functions(&self) -> impl Iterator<Item = (&str, &FunctionFieldSpec<F>)> {
        self.fields.iter().filter_map(|(name, field)| {
            field
                .function
                .as_ref()
                .map(|function| (name.as_str(), function))
        })
    }

    pub fn is_empty_model(&self) -> bool
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.doc.is_empty()
            && self
                .fields
                .values()
                .all(|field| field.is_empty_model_field())
    }

    pub fn field_name_override(&self, field_name: &str) -> Option<&str> {
        self.fields.get(field_name).map(|field| field.name.as_str())
    }

    pub fn field_doc(&self, field_name: &str) -> Option<&F::Text> {
        self.fields
            .get(field_name)
            .and_then(|field| field.doc.as_ref())
    }

    pub fn field_annotation(&self, field_name: &str) -> Option<&F::Text> {
        self.fields
            .get(field_name)
            .and_then(|field| field.annotation.as_ref())
    }

    pub fn field_flattened_annotation(&self, field_name: &str) -> Option<&F::Text> {
        self.fields
            .get(field_name)
            .and_then(|field| field.flattened_annotation.as_ref())
    }

    pub fn field_type(&self, field_name: &str) -> Option<&TypeSpec<F>> {
        self.fields.get(field_name).map(|field| &field.field_type)
    }

    pub fn field_required(&self, field_name: &str) -> bool {
        self.fields
            .get(field_name)
            .is_some_and(|field| field.required)
    }

    pub fn field_omitted(&self, field_name: &str) -> bool
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.fields
            .get(field_name)
            .is_some_and(|field| field.origin.as_ref().is_some_and(FieldPolicy::is_omitted))
    }

    pub fn function(&self, field_name: &str) -> Option<&FunctionFieldSpec<F>> {
        self.fields
            .get(field_name)
            .and_then(|field| field.function.as_ref())
    }

    pub fn function_for_args_field(&self, field_name: &str) -> Option<&FunctionFieldSpec<F>> {
        self.fields.values().find_map(|field| {
            field.function.as_ref().filter(|function| {
                function
                    .arg_fields
                    .iter()
                    .any(|arg_field| arg_field == field_name)
            })
        })
    }
}

impl<F: TypeFamily> EnumSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> EnumSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        EnumSpec {
            name: self.name,
            full_name: self.full_name,
            values: self.values,
            source: self.source.map(|source| source.map_names_with(map)),
        }
    }
}

impl<F: TypeFamily> FlagsSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> FlagsSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        FlagsSpec {
            name: self.name,
            full_name: self.full_name,
            flags: self.flags,
            source: self.source.map(|source| source.map_names_with(map)),
        }
    }
}

impl<F: TypeFamily> RecordFieldSpec<F> {
    /// Defaults make operation arguments omittable, not model or wire fields.
    pub fn api_required(&self, target: GenerationTarget) -> bool
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.required && self.default_for(target).is_none() && self.source_for(target).is_none()
    }

    pub fn default_for(&self, target: GenerationTarget) -> Option<&str>
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.origin
            .as_ref()
            .and_then(|origin| origin.default_for(target))
    }

    pub fn has_default(&self) -> bool
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.origin.as_ref().is_some_and(FieldPolicy::has_default)
    }

    pub fn source_for(&self, target: GenerationTarget) -> Option<&str>
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.origin
            .as_ref()
            .and_then(|origin| origin.source_for(target))
    }

    pub fn has_source(&self) -> bool
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.origin.as_ref().is_some_and(FieldPolicy::is_sourced)
    }

    pub fn api_omitted_for(&self, target: GenerationTarget) -> bool
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.origin
            .as_ref()
            .is_some_and(|origin| origin.api_omitted_for(target))
    }

    fn map_names_with<G, M>(
        self,
        record_full_name: &str,
        field_name: &str,
        map: &mut M,
    ) -> RecordFieldSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        let data = map.map_field_data(record_full_name, field_name, self.data);
        RecordFieldSpec {
            name: self.name,
            doc: self.doc.map(|text| map.map_text(text)),
            annotation: self.annotation.map(|text| map.map_text(text)),
            flattened_annotation: self.flattened_annotation.map(|text| map.map_text(text)),
            field_type: self.field_type.map_names_with(map),
            required: self.required,
            origin: map.map_origin(self.origin),
            flatten_in_api: self.flatten_in_api,
            function: self.function.map(|function| function.map_names_with(map)),
            merge_from_function: self.merge_from_function,
            data,
        }
    }

    fn is_empty_model_field(&self) -> bool
    where
        F: TypeFamily<Origin = Option<FieldPolicy>>,
    {
        self.name.is_empty()
            && self.doc.is_none()
            && self.annotation.is_none()
            && self.flattened_annotation.is_none()
            && !self.required
            && self.origin.is_none()
            && !self.flatten_in_api
            && self.function.is_none()
            && self.merge_from_function.is_none()
    }
}

impl<F: TypeFamily> VariantSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> VariantSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        VariantSpec {
            name: self.name,
            full_name: self.full_name,
            doc: map.map_text(self.doc),
            experimental: self.experimental,
            cases: self
                .cases
                .into_iter()
                .map(|case| case.map_names_with(map))
                .collect(),
            source: self.source.map(|source| source.map_names_with(map)),
        }
    }
}

impl<F: TypeFamily> VariantCaseSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> VariantCaseSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        VariantCaseSpec {
            name: self.name,
            wire_name: self.wire_name,
            doc: map.map_text(self.doc),
            payload: self.payload.map(|payload| payload.map_names_with(map)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationOutputTransformSpec<F: TypeFamily = AuthoredFamily> {
    pub type_name: F::Text,
    pub type_import: F::Text,
    pub transform: F::Text,
}

impl<F: TypeFamily> OperationOutputTransformSpec<F> {
    fn map_names_with<G: TypeFamily, M: ApiSpecTransform<F, G>>(
        self,
        map: &mut M,
    ) -> OperationOutputTransformSpec<G> {
        OperationOutputTransformSpec {
            type_name: map.map_text(self.type_name),
            type_import: map.map_text(self.type_import),
            transform: map.map_text(self.transform),
        }
    }
}

/// The poll of an operation. It changes no model or wire byte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationPollSpec<F: TypeFamily = AuthoredFamily> {
    /// The support helper that turns a request and its response into the next request, or into
    /// nothing to stop.
    pub next: F::Text,
    /// The targets whose API gets the poll. Never empty.
    pub targets: Vec<GenerationTarget>,
    /// The key of the response's list field whose items the item iterator yields. Without it,
    /// there is only the page iterator.
    pub items: Option<String>,
    /// The support helper that turns a page's request and one of its items into the request that
    /// resumes after that item.
    pub resume: F::Text,
}

impl<F: TypeFamily> OperationPollSpec<F> {
    fn map_names_with<G: TypeFamily, M: ApiSpecTransform<F, G>>(
        self,
        map: &mut M,
    ) -> OperationPollSpec<G> {
        OperationPollSpec {
            next: map.map_text(self.next),
            targets: self.targets,
            items: self.items,
            resume: map.map_text(self.resume),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageStringSpec {
    pub default: Option<String>,
    pub by_language: BTreeMap<Language, String>,
    pub default_import: Option<String>,
    pub imports: BTreeMap<Language, String>,
}

impl LanguageStringSpec {
    pub fn for_language(&self, language: Language) -> Option<&str> {
        self.by_language
            .get(&language)
            .or(self.default.as_ref())
            .map(String::as_str)
    }

    pub fn import_for_language(&self, language: Language) -> Option<&str> {
        self.imports
            .get(&language)
            .or(self.default_import.as_ref())
            .map(String::as_str)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.default.is_none() && self.by_language.is_empty()
    }
}

impl TextSpec for LanguageStringSpec {
    fn is_empty(&self) -> bool {
        LanguageStringSpec::is_empty(self)
    }
}

/// One target's text and optional import, selected before binding and planning.
/// This type deliberately cannot perform language selection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SelectedTextSpec {
    pub(crate) value: Option<String>,
    pub(crate) import: Option<String>,
}

impl SelectedTextSpec {
    pub(crate) fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }

    pub(crate) fn import(&self) -> Option<&str> {
        self.import.as_deref()
    }
}

impl TextSpec for SelectedTextSpec {
    fn is_empty(&self) -> bool {
        self.value.is_none()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProtoTypeSpec<F: TypeFamily = AuthoredFamily> {
    pub proto: F::Proto,
    pub reference: F::Text,
    pub type_name: F::Text,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AliasTypeSpec<F: TypeFamily = AuthoredFamily> {
    pub name: F::Alias,
    pub target: Box<TypeSpec<F>>,
    pub type_name: F::Text,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProtoOneofSpec<F: TypeFamily = AuthoredFamily> {
    pub message: F::Proto,
    pub name: String,
}

/// External backing for declarations represented by complete value types.
#[derive(Debug, Clone, PartialEq)]
pub enum ExternalTypeSourceSpec<F: TypeFamily = AuthoredFamily> {
    Proto(ProtoTypeSpec<F>),
    Alias(AliasTypeSpec<F>),
}

/// External backing for variants, including protobuf oneofs that are not
/// independently usable value types.
#[derive(Debug, Clone, PartialEq)]
pub enum ExternalVariantSourceSpec<F: TypeFamily = AuthoredFamily> {
    ProtoOneof(ProtoOneofSpec<F>),
    Alias(AliasTypeSpec<F>),
}

impl<F: TypeFamily> ExternalTypeSourceSpec<F> {
    pub fn proto_type(&self) -> Option<&F::Proto> {
        match self {
            Self::Proto(proto) => Some(&proto.proto),
            Self::Alias(_) => None,
        }
    }

    pub fn proto(&self) -> Option<&ProtoTypeSpec<F>> {
        match self {
            Self::Proto(proto) => Some(proto),
            Self::Alias(_) => None,
        }
    }

    fn map_names_with<G, M>(self, map: &mut M) -> ExternalTypeSourceSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        match self {
            Self::Proto(proto) => ExternalTypeSourceSpec::Proto(proto.map_names_with(map)),
            Self::Alias(alias) => ExternalTypeSourceSpec::Alias(alias.map_names_with(map)),
        }
    }
}

impl<F: TypeFamily> ExternalVariantSourceSpec<F> {
    pub fn proto_oneof(&self) -> Option<&ProtoOneofSpec<F>> {
        match self {
            Self::ProtoOneof(oneof) => Some(oneof),
            Self::Alias(_) => None,
        }
    }

    fn map_names_with<G, M>(self, map: &mut M) -> ExternalVariantSourceSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        match self {
            Self::ProtoOneof(oneof) => {
                ExternalVariantSourceSpec::ProtoOneof(oneof.map_names_with(map))
            }
            Self::Alias(alias) => ExternalVariantSourceSpec::Alias(alias.map_names_with(map)),
        }
    }
}

impl<F: TypeFamily> ProtoTypeSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> ProtoTypeSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        ProtoTypeSpec {
            proto: map.map_proto(self.proto),
            reference: map.map_text(self.reference),
            type_name: map.map_text(self.type_name),
        }
    }
}

impl<F: TypeFamily> AliasTypeSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> AliasTypeSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        AliasTypeSpec {
            name: map.map_alias(self.name),
            target: Box::new(self.target.map_names_with(map)),
            type_name: map.map_text(self.type_name),
        }
    }
}

impl<F: TypeFamily> ProtoOneofSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> ProtoOneofSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        ProtoOneofSpec {
            message: map.map_proto(self.message),
            name: self.name,
        }
    }
}

/// A declaration whose shape is owned by an input format other than native WIT.
///
/// Native WIT declarations carry declaration-specific source metadata when
/// they map to a protobuf type. This enum is deliberately limited to the
/// two remaining cases: a WIT type alias for a protobuf type, or a JSON Schema
/// model. In particular, it cannot represent a native WIT declaration.
#[derive(Debug, Clone, PartialEq)]
pub enum ExternalTypeBindingSpec<F: TypeFamily = AuthoredFamily> {
    ProtoAlias(ProtoAliasBindingSpec<F>),
    JsonModel(JsonModelBindingSpec<F>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProtoAliasBindingSpec<F: TypeFamily = AuthoredFamily> {
    pub proto: F::Proto,
    pub reference: F::Text,
    pub type_name: F::Text,
    pub replacement: Option<TypeReplacementSpec<F>>,
    pub authored_type: Option<TypeSpec<F>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JsonModelBindingSpec<F: TypeFamily = AuthoredFamily> {
    pub model: F::Json,
    pub type_name: F::Text,
}

impl<F: TypeFamily> ExternalTypeBindingSpec<F> {
    pub fn proto_alias(&self) -> Option<&ProtoAliasBindingSpec<F>> {
        match self {
            Self::ProtoAlias(binding) => Some(binding),
            Self::JsonModel(_) => None,
        }
    }

    pub fn json_model(&self) -> Option<&F::Json> {
        match self {
            Self::ProtoAlias(_) => None,
            Self::JsonModel(binding) => Some(&binding.model),
        }
    }

    pub fn type_name(&self) -> &F::Text {
        match self {
            Self::ProtoAlias(binding) => &binding.type_name,
            Self::JsonModel(binding) => &binding.type_name,
        }
    }

    pub fn reference(&self) -> Option<&F::Text> {
        self.proto_alias().map(|binding| &binding.reference)
    }

    pub fn replacement(&self) -> Option<&TypeReplacementSpec<F>> {
        self.proto_alias()
            .and_then(|binding| binding.replacement.as_ref())
    }

    pub fn authored_type(&self) -> Option<&TypeSpec<F>> {
        self.proto_alias()
            .and_then(|binding| binding.authored_type.as_ref())
    }

    fn map_names_with<G, M>(self, map: &mut M) -> ExternalTypeBindingSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        match self {
            Self::ProtoAlias(binding) => {
                ExternalTypeBindingSpec::ProtoAlias(ProtoAliasBindingSpec {
                    proto: map.map_proto(binding.proto),
                    reference: map.map_text(binding.reference),
                    type_name: map.map_text(binding.type_name),
                    replacement: binding
                        .replacement
                        .map(|replacement| replacement.map_names_with(map)),
                    authored_type: binding
                        .authored_type
                        .map(|authored_type| authored_type.map_names_with(map)),
                })
            }
            Self::JsonModel(binding) => ExternalTypeBindingSpec::JsonModel(JsonModelBindingSpec {
                model: map.map_json(binding.model),
                type_name: map.map_text(binding.type_name),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeReplacementSpec<F: TypeFamily = AuthoredFamily> {
    pub type_name: F::Text,
    pub from_proto: F::Text,
    pub to_proto: F::Text,
}

impl<F: TypeFamily> TypeReplacementSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> TypeReplacementSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        TypeReplacementSpec {
            type_name: map.map_text(self.type_name),
            from_proto: map.map_text(self.from_proto),
            to_proto: map.map_text(self.to_proto),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JsonModelSpec<N> {
    pub name: N,
    pub model_name: String,
    pub schema: serde_json::Value,
}

impl<N: AsRef<str>> AsRef<str> for JsonModelSpec<N> {
    fn as_ref(&self) -> &str {
        self.name.as_ref()
    }
}

/// A WIT alias marked with `@nexus.type-parameter`.
///
/// `full_name` is the stable alias identity used when correlating occurrences
/// through nested models and operation inputs/outputs. `name` is the emitted
/// language identifier derived from the authored alias name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TypeParameterSpec {
    pub name: String,
    pub full_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeParameterUsage {
    pub parameter: TypeParameterSpec,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeSpec<F: TypeFamily = AuthoredFamily> {
    Bool,
    Int(IntSpec),
    Float,
    String,
    Bytes,
    Option(Box<TypeSpec<F>>),
    List(Box<TypeSpec<F>>),
    Tuple(Vec<TypeSpec<F>>),
    Map(Box<TypeSpec<F>>, Box<TypeSpec<F>>),
    Result {
        ok: Option<Box<TypeSpec<F>>>,
        err: Option<Box<TypeSpec<F>>>,
    },
    TypeParameter(TypeParameterSpec),
    Record(F::Record),
    Enum(F::Enum),
    Flags(F::Flags),
    Variant(F::Variant),
    Resource(F::Resource),
    External(ExternalTypeSpec<F>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntSpec {
    I32,
    I64,
    U32,
    U64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExternalTypeSpec<F: TypeFamily = AuthoredFamily> {
    Proto(F::Proto),
    Json(F::Json),
    Alias(AliasTypeSpec<F>),
}

impl<F: TypeFamily> TypeSpec<F> {
    pub fn map_names<G, M>(self, mut map: M) -> TypeSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        self.map_names_with(&mut map)
    }

    fn map_names_with<G, M>(self, map: &mut M) -> TypeSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        match self {
            TypeSpec::Bool => TypeSpec::Bool,
            TypeSpec::Int(int) => TypeSpec::Int(int),
            TypeSpec::Float => TypeSpec::Float,
            TypeSpec::String => TypeSpec::String,
            TypeSpec::Bytes => TypeSpec::Bytes,
            TypeSpec::Option(inner) => TypeSpec::Option(Box::new(inner.map_names_with(map))),
            TypeSpec::List(inner) => TypeSpec::List(Box::new(inner.map_names_with(map))),
            TypeSpec::Tuple(items) => TypeSpec::Tuple(
                items
                    .into_iter()
                    .map(|item| item.map_names_with(map))
                    .collect(),
            ),
            TypeSpec::Map(key, value) => TypeSpec::Map(
                Box::new(key.map_names_with(map)),
                Box::new(value.map_names_with(map)),
            ),
            TypeSpec::Result { ok, err } => TypeSpec::Result {
                ok: ok.map(|ok| Box::new(ok.map_names_with(map))),
                err: err.map(|err| Box::new(err.map_names_with(map))),
            },
            TypeSpec::TypeParameter(parameter) => TypeSpec::TypeParameter(parameter),
            TypeSpec::Record(type_name) => TypeSpec::Record(map.map_record(type_name)),
            TypeSpec::Enum(type_name) => TypeSpec::Enum(map.map_enum(type_name)),
            TypeSpec::Flags(type_name) => TypeSpec::Flags(map.map_flags(type_name)),
            TypeSpec::Variant(type_name) => TypeSpec::Variant(map.map_variant(type_name)),
            TypeSpec::Resource(type_name) => TypeSpec::Resource(map.map_resource(type_name)),
            TypeSpec::External(external) => TypeSpec::External(external.map_names_with(map)),
        }
    }

    pub(crate) fn without_option(&self) -> &TypeSpec<F> {
        match self {
            TypeSpec::Option(inner) => inner.without_option(),
            _ => self,
        }
    }

    pub(crate) fn validation_type(&self) -> &TypeSpec<F> {
        match self {
            TypeSpec::External(ExternalTypeSpec::Alias(alias)) => alias.target.validation_type(),
            _ => self,
        }
    }
}

impl<F> TypeSpec<F>
where
    F: TypeFamily,
    F::Record: AsRef<str>,
    F::Enum: AsRef<str>,
    F::Flags: AsRef<str>,
    F::Variant: AsRef<str>,
    F::Resource: AsRef<str>,
    F::Proto: AsRef<str>,
    F::Json: AsRef<str>,
    F::Alias: AsRef<str>,
{
    pub fn reference(&self) -> Option<&str> {
        match self {
            TypeSpec::Record(type_name) => Some(type_name.as_ref()),
            TypeSpec::Enum(type_name) => Some(type_name.as_ref()),
            TypeSpec::Flags(type_name) => Some(type_name.as_ref()),
            TypeSpec::Variant(type_name) => Some(type_name.as_ref()),
            TypeSpec::Resource(type_name) => Some(type_name.as_ref()),
            TypeSpec::External(external) => external.reference(),
            _ => None,
        }
    }

    pub(crate) fn to_type_string(&self) -> String {
        match self {
            TypeSpec::Bool => "bool".to_string(),
            TypeSpec::Int(IntSpec::I32) => "s32".to_string(),
            TypeSpec::Int(IntSpec::I64) => "s64".to_string(),
            TypeSpec::Int(IntSpec::U32) => "u32".to_string(),
            TypeSpec::Int(IntSpec::U64) => "u64".to_string(),
            TypeSpec::Float => "float64".to_string(),
            TypeSpec::String => "string".to_string(),
            TypeSpec::Bytes => "bytes".to_string(),
            TypeSpec::Option(inner) => {
                format!("option<{}>", inner.to_type_string())
            }
            TypeSpec::List(inner) => format!("list<{}>", inner.to_type_string()),
            TypeSpec::Tuple(items) => format!(
                "tuple<{}>",
                items
                    .iter()
                    .map(TypeSpec::to_type_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            TypeSpec::Map(key, value) => {
                format!("map<{}, {}>", key.to_type_string(), value.to_type_string())
            }
            TypeSpec::Result { ok, err } => match (ok, err) {
                (Some(ok), Some(err)) => {
                    format!("result<{}, {}>", ok.to_type_string(), err.to_type_string())
                }
                (Some(ok), None) => format!("result<{}>", ok.to_type_string()),
                (None, Some(err)) => format!("result<_, {}>", err.to_type_string()),
                (None, None) => "result".to_string(),
            },
            TypeSpec::TypeParameter(parameter) => parameter.name.clone(),
            TypeSpec::Record(type_name) => type_name.as_ref().to_string(),
            TypeSpec::Enum(type_name) => type_name.as_ref().to_string(),
            TypeSpec::Flags(type_name) => type_name.as_ref().to_string(),
            TypeSpec::Variant(type_name) => type_name.as_ref().to_string(),
            TypeSpec::Resource(type_name) => type_name.as_ref().to_string(),
            TypeSpec::External(external) => external.to_type_string(),
        }
    }
}

impl<F: TypeFamily> ExternalTypeSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> ExternalTypeSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        match self {
            ExternalTypeSpec::Proto(type_name) => ExternalTypeSpec::Proto(map.map_proto(type_name)),
            ExternalTypeSpec::Json(type_name) => ExternalTypeSpec::Json(map.map_json(type_name)),
            ExternalTypeSpec::Alias(alias) => ExternalTypeSpec::Alias(alias.map_names_with(map)),
        }
    }
}

impl<F> ExternalTypeSpec<F>
where
    F: TypeFamily,
    F::Proto: AsRef<str>,
    F::Json: AsRef<str>,
    F::Alias: AsRef<str>,
{
    pub fn reference(&self) -> Option<&str> {
        match self {
            ExternalTypeSpec::Proto(type_name) => Some(type_name.as_ref()),
            ExternalTypeSpec::Json(type_name) => Some(type_name.as_ref()),
            ExternalTypeSpec::Alias(alias) => Some(alias.name.as_ref()),
        }
    }

    pub(crate) fn to_type_string(&self) -> String {
        self.reference().unwrap_or_default().to_string()
    }
}

impl<F> ApiSpec<F>
where
    F: TypeFamily<Origin = Option<FieldPolicy>>,
    F::Record: AsRef<str>,
    F::Variant: AsRef<str>,
{
    /// Returns declared parameters first, then field dependencies in first-use order.
    /// Selected field annotations are authoritative, so an overridden field does not
    /// contribute parameters.
    pub(crate) fn record_type_parameters(&self, record_name: &str) -> Vec<TypeParameterUsage> {
        let mut parameters = IndexMap::<String, TypeParameterUsage>::new();
        let mut visiting = std::collections::BTreeSet::new();
        self.collect_record_type_parameters(record_name, &mut visiting, &mut parameters, &|_| None);
        parameters.into_values().collect()
    }

    /// Explicit dependencies not carried by this record's fields.
    pub(crate) fn record_phantom_type_parameters(
        &self,
        record_name: &str,
    ) -> Vec<TypeParameterSpec> {
        let Some(record) = self.record(record_name) else {
            return Vec::new();
        };
        let mut fields = IndexMap::new();
        let mut visiting = std::collections::BTreeSet::from([record_name.to_string()]);
        self.collect_record_field_type_parameters(record, &mut visiting, &mut fields, &|_| None);
        record
            .declared_type_parameters
            .iter()
            .filter(|parameter| !fields.contains_key(&parameter.full_name))
            .cloned()
            .collect()
    }

    /// Returns a variant's parameters in first-use order, recursively walking
    /// case payload containers and referenced records/variants.
    pub(crate) fn variant_type_parameters(&self, variant_name: &str) -> Vec<TypeParameterUsage> {
        let mut parameters = IndexMap::<String, TypeParameterUsage>::new();
        let mut visiting = std::collections::BTreeSet::new();
        self.collect_variant_type_parameters(variant_name, &mut visiting, &mut parameters, &|_| {
            None
        });
        parameters.into_values().collect()
    }

    pub(crate) fn type_parameters(&self, value: &TypeSpec<F>) -> Vec<TypeParameterUsage> {
        let mut parameters = IndexMap::<String, TypeParameterUsage>::new();
        let mut visiting = std::collections::BTreeSet::new();
        self.collect_type_parameters(value, &mut visiting, &mut parameters, &|_| None);
        parameters.into_values().collect()
    }

    fn collect_record_type_parameters(
        &self,
        record_name: &str,
        visiting: &mut std::collections::BTreeSet<String>,
        parameters: &mut IndexMap<String, TypeParameterUsage>,
        proto_record: &dyn Fn(&F::Proto) -> Option<String>,
    ) {
        if !visiting.insert(record_name.to_string()) {
            return;
        }
        if let Some(record) = self.record(record_name) {
            for parameter in &record.declared_type_parameters {
                parameters
                    .entry(parameter.full_name.clone())
                    .or_insert_with(|| TypeParameterUsage {
                        parameter: parameter.clone(),
                    });
            }
            self.collect_record_field_type_parameters(record, visiting, parameters, proto_record);
        }
        visiting.remove(record_name);
    }

    fn collect_record_field_type_parameters(
        &self,
        record: &RecordSpec<F>,
        visiting: &mut std::collections::BTreeSet<String>,
        parameters: &mut IndexMap<String, TypeParameterUsage>,
        proto_record: &dyn Fn(&F::Proto) -> Option<String>,
    ) {
        for field in record.fields.values() {
            if field.origin.as_ref().is_some_and(FieldPolicy::is_omitted)
                || field
                    .annotation
                    .as_ref()
                    .is_some_and(|annotation| !annotation.is_empty())
            {
                continue;
            }
            self.collect_type_parameters(&field.field_type, visiting, parameters, proto_record);
        }
    }

    fn collect_variant_type_parameters(
        &self,
        variant_name: &str,
        visiting: &mut std::collections::BTreeSet<String>,
        parameters: &mut IndexMap<String, TypeParameterUsage>,
        proto_record: &dyn Fn(&F::Proto) -> Option<String>,
    ) {
        if !visiting.insert(variant_name.to_string()) {
            return;
        }
        if let Some(variant) = self.variant(variant_name) {
            for case in &variant.cases {
                if let Some(payload) = &case.payload {
                    self.collect_type_parameters(payload, visiting, parameters, proto_record);
                }
            }
        }
        visiting.remove(variant_name);
    }

    fn collect_type_parameters(
        &self,
        value: &TypeSpec<F>,
        visiting: &mut std::collections::BTreeSet<String>,
        parameters: &mut IndexMap<String, TypeParameterUsage>,
        proto_record: &dyn Fn(&F::Proto) -> Option<String>,
    ) {
        match value {
            TypeSpec::TypeParameter(parameter) => {
                if !parameters.contains_key(&parameter.full_name) {
                    parameters.insert(
                        parameter.full_name.clone(),
                        TypeParameterUsage {
                            parameter: parameter.clone(),
                        },
                    );
                }
            }
            TypeSpec::Option(inner) | TypeSpec::List(inner) => {
                self.collect_type_parameters(inner, visiting, parameters, proto_record)
            }
            TypeSpec::Tuple(items) => {
                for item in items {
                    self.collect_type_parameters(item, visiting, parameters, proto_record);
                }
            }
            TypeSpec::Map(key, value) => {
                self.collect_type_parameters(key, visiting, parameters, proto_record);
                self.collect_type_parameters(value, visiting, parameters, proto_record);
            }
            TypeSpec::Result { ok, err } => {
                if let Some(ok) = ok {
                    self.collect_type_parameters(ok, visiting, parameters, proto_record);
                }
                if let Some(err) = err {
                    self.collect_type_parameters(err, visiting, parameters, proto_record);
                }
            }
            TypeSpec::Record(record) => self.collect_record_type_parameters(
                record.as_ref(),
                visiting,
                parameters,
                proto_record,
            ),
            TypeSpec::Variant(variant) => self.collect_variant_type_parameters(
                variant.as_ref(),
                visiting,
                parameters,
                proto_record,
            ),
            TypeSpec::External(ExternalTypeSpec::Alias(alias)) => {
                self.collect_type_parameters(&alias.target, visiting, parameters, proto_record)
            }
            TypeSpec::External(ExternalTypeSpec::Proto(proto)) => {
                if let Some(record_name) = proto_record(proto) {
                    self.collect_record_type_parameters(
                        &record_name,
                        visiting,
                        parameters,
                        proto_record,
                    );
                }
            }
            TypeSpec::Bool
            | TypeSpec::Int(_)
            | TypeSpec::Float
            | TypeSpec::String
            | TypeSpec::Bytes
            | TypeSpec::Enum(_)
            | TypeSpec::Flags(_)
            | TypeSpec::Resource(_)
            | TypeSpec::External(ExternalTypeSpec::Json(_)) => {}
        }
    }
}

impl<F> ApiSpec<F>
where
    F: TypeFamily<Origin = Option<FieldPolicy>>,
    F::Proto: AsRef<str>,
    F::Record: AsRef<str>,
    F::Variant: AsRef<str>,
{
    /// Before planning, a proto-backed record appears as its proto type, so this walks the record.
    pub(crate) fn type_parameters_through_protos(
        &self,
        value: &TypeSpec<F>,
    ) -> Vec<TypeParameterUsage> {
        let mut parameters = IndexMap::<String, TypeParameterUsage>::new();
        let mut visiting = std::collections::BTreeSet::new();
        let proto_record = |proto: &F::Proto| {
            self.record_for_proto(proto.as_ref())
                .map(|record| record.full_name.clone())
        };
        self.collect_type_parameters(value, &mut visiting, &mut parameters, &proto_record);
        parameters.into_values().collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionFieldSpec<F: TypeFamily = AuthoredFamily> {
    pub primary: bool,
    pub result: FunctionResultSpec<F>,
    pub args_field: String,
    pub arg_fields: Vec<String>,
    pub args: FunctionArgsSpec<F>,
    pub alternate_type: Option<TypeSpec<F>>,
    pub converter: Option<String>,
    pub name_extractor: Option<String>,
    pub call_extractor: Option<String>,
    pub call_metadata_type: Option<String>,
    pub result_type_parameter: Option<String>,
    pub type_descriptor: Option<FunctionTypeDescriptorSpec<F>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FunctionArgsSpec<F: TypeFamily = AuthoredFamily> {
    Varargs {
        prefix: Vec<FunctionArgSpec<F>>,
        typescript_drop_prefix: bool,
    },
    Fixed(Vec<FunctionArgSpec<F>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionArgSpec<F: TypeFamily = AuthoredFamily> {
    pub name: String,
    pub field_type: TypeSpec<F>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FunctionResultSpec<F: TypeFamily = AuthoredFamily> {
    Authored(TypeSpec<F>),
    Annotation(F::Text),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionTypeDescriptorSpec<F: TypeFamily = AuthoredFamily> {
    pub value_type: F::Text,
    pub args_type: F::Text,
}

impl<F: TypeFamily> FunctionFieldSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> FunctionFieldSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        FunctionFieldSpec {
            primary: self.primary,
            result: self.result.map_names_with(map),
            args_field: self.args_field,
            arg_fields: self.arg_fields,
            args: self.args.map_names_with(map),
            alternate_type: self
                .alternate_type
                .map(|alternate_type| alternate_type.map_names_with(map)),
            converter: self.converter,
            name_extractor: self.name_extractor,
            call_extractor: self.call_extractor,
            call_metadata_type: self.call_metadata_type,
            result_type_parameter: self.result_type_parameter,
            type_descriptor: self
                .type_descriptor
                .and_then(|descriptor| map.map_function_type_descriptor(descriptor)),
        }
    }
}

impl<F: TypeFamily> FunctionArgsSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> FunctionArgsSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        match self {
            FunctionArgsSpec::Varargs {
                prefix,
                typescript_drop_prefix,
            } => FunctionArgsSpec::Varargs {
                prefix: prefix
                    .into_iter()
                    .map(|arg| arg.map_names_with(map))
                    .collect(),
                typescript_drop_prefix,
            },
            FunctionArgsSpec::Fixed(args) => FunctionArgsSpec::Fixed(
                args.into_iter()
                    .map(|arg| arg.map_names_with(map))
                    .collect(),
            ),
        }
    }
}

impl<F: TypeFamily> FunctionArgSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> FunctionArgSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        FunctionArgSpec {
            name: self.name,
            field_type: self.field_type.map_names_with(map),
        }
    }
}

impl<F: TypeFamily> FunctionResultSpec<F> {
    fn map_names_with<G, M>(self, map: &mut M) -> FunctionResultSpec<G>
    where
        G: TypeFamily,
        M: ApiSpecTransform<F, G>,
    {
        match self {
            FunctionResultSpec::Authored(authored_type) => {
                FunctionResultSpec::Authored(authored_type.map_names_with(map))
            }
            FunctionResultSpec::Annotation(annotation) => {
                FunctionResultSpec::Annotation(map.map_text(annotation))
            }
        }
    }
}

/// A semantic compiler pass over an API-spec tree.
///
/// The shared tree traversal retains module structure and source metadata;
/// implementations provide the leaf-level transformation for the pass.
pub trait CompilerPass<From: TypeFamily, To: TypeFamily> {
    type Error;

    fn transform_leaf(&mut self, leaf: ApiSpecLeaf<From>) -> Result<ApiSpecLeaf<To>, Self::Error>;

    /// Apply this pass to the full tree.
    fn apply(self, tree: ApiSpecTree<From>) -> Result<ApiSpecTree<To>, Self::Error>
    where
        Self: Sized,
    {
        let mut pass = self;
        transform_tree(tree, &mut pass)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiSpecTree<F: TypeFamily = AuthoredFamily> {
    pub root: ApiSpecNode<F>,
}

impl ApiSpecTree<AuthoredFamily> {
    pub fn single(spec: ApiSpec) -> Self {
        Self {
            root: ApiSpecNode::Leaf(ApiSpecLeaf {
                module_path: ModulePath::default(),
                source_root: PathBuf::new(),
                source_path: PathBuf::new(),
                spec,
            }),
        }
    }

    pub fn into_single_spec(self) -> Option<ApiSpec> {
        match self.root {
            ApiSpecNode::Leaf(leaf) => Some(leaf.spec),
            ApiSpecNode::Branch(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ApiSpecNode<F: TypeFamily = AuthoredFamily> {
    Leaf(ApiSpecLeaf<F>),
    Branch(ApiSpecBranch<F>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiSpecBranch<F: TypeFamily = AuthoredFamily> {
    pub module_path: ModulePath,
    pub children: BTreeMap<String, ApiSpecNode<F>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiSpecLeaf<F: TypeFamily = AuthoredFamily> {
    pub module_path: ModulePath,
    pub source_root: PathBuf,
    pub source_path: PathBuf,
    pub spec: ApiSpec<F>,
}

fn transform_tree<F, G, P>(tree: ApiSpecTree<F>, pass: &mut P) -> Result<ApiSpecTree<G>, P::Error>
where
    F: TypeFamily,
    G: TypeFamily,
    P: CompilerPass<F, G>,
{
    fn transform_node<F, G, P>(
        node: ApiSpecNode<F>,
        pass: &mut P,
    ) -> Result<ApiSpecNode<G>, P::Error>
    where
        F: TypeFamily,
        G: TypeFamily,
        P: CompilerPass<F, G>,
    {
        match node {
            ApiSpecNode::Leaf(leaf) => pass.transform_leaf(leaf).map(ApiSpecNode::Leaf),
            ApiSpecNode::Branch(branch) => Ok(ApiSpecNode::Branch(ApiSpecBranch {
                module_path: branch.module_path,
                children: branch
                    .children
                    .into_iter()
                    .map(|(name, child)| Ok((name, transform_node(child, pass)?)))
                    .collect::<Result<_, _>>()?,
            })),
        }
    }

    Ok(ApiSpecTree {
        root: transform_node(tree.root, pass)?,
    })
}
