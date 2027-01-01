use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use heck::ToUpperCamelCase;
use indexmap::IndexMap;
use prost_types::FileOptions;

use crate::descriptors::DescriptorIndex;
use crate::error::{Error, Result};
use crate::nexgen_config::GenerationTarget;
use crate::spec::{
    AliasTypeSpec, ApiSpec, ApiSpecTransform, ExternalTypeSourceSpec, ExternalTypeSpec,
    ExternalVariantSourceSpec, FunctionArgSpec, FunctionArgsSpec, FunctionFieldSpec,
    FunctionResultSpec, JsonModelSpec, ModulePath, OperationSpec, RecordSpec, ResourceFieldSpec,
    SelectedFamily, SelectedResourceType, SelectedTextSpec, ServiceSpec, Symbol, TypeDeclSpec,
    TypeFamily, TypeReplacementSpec, TypeSpec,
};
use crate::spec::{ApiSpecLeaf, ApiSpecNode, ApiSpecTree, CompilerPass};

mod authored_validation;
mod emitted_names;
mod operation_binding;
mod operation_lowering;
mod poll_validation;
mod proto;
mod reachability;
mod record_backing;
mod resource_resolution;
mod selected_validation;
mod selection;
mod type_planning;

pub(crate) use authored_validation::AuthoredValidationPass;
pub(crate) use emitted_names::EmittedNameResolutionPass;
pub(crate) use emitted_names::build_json_name_manifest;
pub(crate) use operation_binding::{
    OperationBindingPass, OperationBoundFamily, OperationBoundOperation, OperationBoundResource,
};
pub(crate) use operation_lowering::{OperationLoweredFamily, OperationLoweringPass};
pub(crate) use poll_validation::PollValidationPass;
pub(crate) use proto::{message_model_name, relative_descriptor_name};
pub(crate) use reachability::ReachabilityPass;
pub(crate) use resource_resolution::{
    RequestPlan, RequestPlanField, RequestPlanSource, ResolvedResourceBindingSource,
    ResolvedResourceHolder, ResolvedResourceMethodBinding, ResolvedResourceReturnSpec,
    ResolvedResourceSpec, ResourceBoundData, ResourceBoundFamily, ResourceResolutionPass,
};
pub(crate) use selected_validation::SelectedValidationPass;
pub(crate) use selection::LanguageSelectionPass;
#[cfg(test)]
pub(crate) use selection::select_spec;
pub(crate) use type_planning::TypePlanningPass;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlannedFamily;

impl TypeFamily for PlannedFamily {
    type Origin = Option<crate::spec::FieldPolicy>;
    type SpecData = PlannedSpecData;
    type Record = PlannedRecordType;
    type Enum = PlannedEnumType;
    type Flags = PlannedFlagsType;
    type Variant = PlannedVariantType;
    type Resource = PlannedResourceType;
    type Proto = PlannedProtoType;
    type Json = PlannedJsonType;
    type Alias = PlannedAliasType;
    type ServiceData = ();
    type RecordData = PlannedRecordData;
    type ResourceData = PlannedResource;
    type OperationData = PlannedOperationData;
    type FieldData = PlannedFieldData;
    type Text = SelectedTextSpec;
}

pub(crate) type PlannedSpec = ApiSpec<PlannedFamily>;
pub(crate) type PlannedType = TypeSpec<PlannedFamily>;

pub(super) fn materialize_selected_replacement(
    replacement: &TypeReplacementSpec<OperationLoweredFamily>,
) -> TypeReplacementSpec<PlannedFamily> {
    TypeReplacementSpec {
        type_name: replacement.type_name.clone(),
        from_proto: replacement.from_proto.clone(),
        to_proto: replacement.to_proto.clone(),
    }
}

pub(crate) fn operation_input_model(
    operation: &OperationSpec<PlannedFamily>,
) -> Option<&PlannedType> {
    match operation.input_type() {
        Some(input) if planned_type_is_model_shaped(input) => Some(input),
        Some(_) => panic!("planned operation inputs are model-shaped when present"),
        None => None,
    }
}

pub(crate) fn flattened_list_field<'a>(
    api_plan: &'a PlannedSpec,
    item: &PlannedType,
) -> Option<(&'a str, &'a crate::spec::RecordFieldSpec<PlannedFamily>)> {
    let TypeSpec::Record(record) = item else {
        return None;
    };
    let record = api_plan.record(&record.full_name)?;
    let mut fields = record.fields.iter().filter(|(_, field)| {
        !field
            .origin
            .as_ref()
            .is_some_and(crate::spec::FieldPolicy::is_omitted)
    });
    let (key, field) = fields.next().filter(|_| record.flatten_in_api)?;
    fields.next().is_none().then_some((key.as_str(), field))
}

pub(crate) fn planned_type_is_model_shaped(planned_type: &PlannedType) -> bool {
    matches!(
        planned_type,
        TypeSpec::External(ExternalTypeSpec::Proto(PlannedProtoType::Message(_)))
            | TypeSpec::External(ExternalTypeSpec::Json(_))
            | TypeSpec::Record(_)
    )
}

pub(crate) fn operation_output_direct_result(operation: &OperationSpec<PlannedFamily>) -> bool {
    matches!(
        operation.output_type(),
        Some(TypeSpec::Resource(PlannedResourceType {
            wire_type: None,
            ..
        }))
    )
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedOperationResourceReturn {
    pub(crate) resource_type_name: String,
    pub(crate) bindings: Vec<PlannedOperationResourceFieldBinding>,
    pub(crate) holder: Option<PlannedResourceHolder>,
}

/// The result record that holds the returned resource, by model and field names. Its other
/// fields have the same names in the wire record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedResourceHolder {
    pub(crate) record_full_name: String,
    pub(crate) model_name: String,
    /// The record's fields in order. The resource field holds the resource.
    pub(crate) fields: Vec<PlannedResourceHolderField>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedResourceHolderField {
    pub(crate) name: String,
    pub(crate) proto_name: String,
    pub(crate) required: bool,
    pub(crate) resource: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedOperationResourceFieldBinding {
    pub(crate) field_name: String,
    pub(crate) optional: bool,
    pub(crate) source: ResolvedResourceBindingSource,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedResource {
    pub(crate) name: String,
    pub(crate) doc: Option<String>,
    pub(crate) type_name: String,
    pub(crate) type_parameters: Vec<crate::spec::TypeParameterSpec>,
    pub(crate) fields: Vec<PlannedResourceField>,
    pub(crate) methods: Vec<PlannedResourceMethod>,
    /// The method the end of an `async with` block calls, from `@nexus.close`.
    pub(crate) close: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedResourceField {
    pub(crate) name: String,
    pub(crate) optional: bool,
    pub(crate) kind: PlannedType,
    pub(crate) function: Option<FunctionFieldSpec<PlannedFamily>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedResourceMethod {
    pub(crate) name: String,
    pub(crate) doc: Option<String>,
    pub(crate) params: Vec<PlannedResourceField>,
    pub(crate) result: Option<PlannedResourceMethodResult>,
    pub(crate) varargs: Option<String>,
    /// Targets whose resource class leaves this method out, from `@nexus.api-omit`.
    pub(crate) api_omitted: BTreeSet<GenerationTarget>,
    /// The parameters that fill a request field with a `@nexus.source`, for each target of the
    /// source.
    pub(crate) sourced_params: BTreeMap<GenerationTarget, BTreeSet<String>>,
    pub(crate) binding: PlannedResourceMethodBindingSpec,
    /// Set by `@nexus.impl` for each target that it gives a support function.
    pub(crate) implementations: BTreeMap<GenerationTarget, PlannedMethodImplementation>,
}

/// The method calls its operation hook, and this support function implements the hook at the end of
/// the interceptor chain.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedMethodImplementation {
    pub(crate) function: String,
    pub(crate) sync: bool,
    pub(crate) rpc_options: bool,
    /// Resolution leaves only the operation output here. None returns nothing.
    pub(crate) returns: Option<PlannedResourceMethodResult>,
    /// If set, the method returns an iterator of these items, and `returns` is `None`.
    pub(crate) returns_items: Option<PlannedImplementationItem>,
}

/// The record type that the iterator of a method with `python-returns-items` yields.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedImplementationItem {
    pub(crate) model_name: String,
    /// The names of the model's type parameters.
    pub(crate) type_parameters: Vec<String>,
}

impl PlannedResource {
    /// The methods of the resource class of `target`, each as that target has it.
    pub(crate) fn methods_for(
        &self,
        target: GenerationTarget,
    ) -> impl Iterator<Item = Cow<'_, PlannedResourceMethod>> {
        self.methods
            .iter()
            .filter(move |method| !method.omitted_for(target))
            .map(move |method| method.for_target(target, &self.fields))
    }

    /// A target without the close method has nothing to call at the end of a scope, so its
    /// resource is not a context manager.
    pub(crate) fn close_for(&self, target: GenerationTarget) -> Option<&str> {
        let close = self.close.as_deref()?;
        self.methods_for(target)
            .any(|method| method.name == close)
            .then_some(close)
    }
}

impl PlannedResourceMethod {
    pub(crate) fn omitted_for(&self, target: GenerationTarget) -> bool {
        self.api_omitted.contains(&target)
    }

    /// Returns the method as `target` has it. A caller of the target never passes a field that
    /// has a source there, so the method is the one that the WIT would declare with no parameter
    /// for that field. A resource field of the same name then fills the request field, and
    /// without one the plan leaves the field to its source.
    fn for_target(
        &self,
        target: GenerationTarget,
        resource_fields: &[PlannedResourceField],
    ) -> Cow<'_, Self> {
        let Some(sourced) = self
            .sourced_params
            .get(&target)
            .filter(|params| !params.is_empty())
        else {
            return Cow::Borrowed(self);
        };
        let mut method = self.clone();
        method.params.retain(|param| !sourced.contains(&param.name));
        if let PlannedResourceMethodBindingSpec::Operation {
            request_plan: RequestPlan::Construct { fields, .. },
            ..
        } = &mut method.binding
        {
            fields.retain_mut(|field| {
                let RequestPlan::Source(RequestPlanSource::MethodParam(param)) = &field.value
                else {
                    return true;
                };
                if !sourced.contains(param) {
                    return true;
                }
                let has_resource_field = resource_fields
                    .iter()
                    .any(|resource_field| resource_field.name == *param);
                if has_resource_field {
                    field.value =
                        RequestPlan::Source(RequestPlanSource::ResourceField(param.clone()));
                }
                has_resource_field
            });
        }
        Cow::Owned(method)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedResourceMethodResult {
    pub(crate) kind: PlannedResourceMethodResultKind,
    pub(crate) optional: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlannedResourceMethodResultKind {
    Resource {
        type_name: String,
        type_parameters: Vec<crate::spec::TypeParameterSpec>,
    },
    Value(PlannedType),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlannedResourceMethodBindingSpec {
    Operation {
        operation_name: String,
        request_plan: RequestPlan,
        direct_return: bool,
    },
    Stub,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedProtoTypeInfo {
    pub(crate) full_name: String,
    pub(crate) package: String,
    pub(crate) file_name: Option<String>,
    pub(crate) file_options: Option<FileOptions>,
    pub(crate) reference: SelectedTextSpec,
    pub(crate) type_name: SelectedTextSpec,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PlannedRecordData {
    pub(crate) proto: Option<PlannedProtoTypeInfo>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PlannedFieldData {
    pub(crate) has_presence: Option<bool>,
    pub(crate) wire_binding: Option<PlannedWireFieldBinding>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlannedWireFieldBinding {
    Value {
        wire_name: String,
        wire_type: PlannedType,
    },
    VariantMembers {
        wire_name: String,
        members: Vec<PlannedWireVariantMember>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedWireVariantMember {
    pub(crate) wire_name: String,
    pub(crate) wire_type: PlannedType,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PlannedOperationData {
    pub(crate) output_resource_return: Option<PlannedOperationResourceReturn>,
    /// A request value can't give its type at runtime, so the call passes these types.
    pub(crate) runtime_type_parameters: Vec<crate::spec::TypeParameterSpec>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedEnumType {
    pub(crate) full_name: String,
    pub(crate) name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedFlagsType {
    pub(crate) full_name: String,
    pub(crate) name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedVariantType {
    pub(crate) full_name: String,
    pub(crate) name: String,
}

impl AsRef<str> for PlannedVariantType {
    fn as_ref(&self) -> &str {
        &self.full_name
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedAliasType {
    pub(crate) name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedJsonType {
    pub(crate) full_name: String,
    pub(crate) module_path: Option<ModulePath>,
    pub(crate) model_name: String,
    pub(crate) schema: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PlannedSpecData {
    pub(crate) module_imports: BTreeMap<ModulePath, BTreeSet<String>>,
    /// The emitted identifier of every JSON model declared in *another* module,
    /// keyed by model full name. A leaf cannot derive these: the `x-<lang>-name`
    /// override that moves an identifier is declared in the other input file, so
    /// `EmittedNameResolutionPass` resolves them from the tree-wide manifest and
    /// records them here for the generators' `$ref` registries.
    pub(crate) cross_module_model_names: BTreeMap<String, String>,
}

impl AsRef<str> for PlannedJsonType {
    fn as_ref(&self) -> &str {
        &self.full_name
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlannedProtoType {
    Message(PlannedProtoMessageType),
    Enum(PlannedProtoEnumType),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedProtoMessageType {
    pub(crate) proto: PlannedProtoTypeInfo,
    pub(crate) model_name: String,
    pub(crate) replacement: Option<TypeReplacementSpec<PlannedFamily>>,
    pub(crate) authored_type: Option<Box<PlannedType>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedProtoEnumType {
    pub(crate) proto: PlannedProtoTypeInfo,
    pub(crate) name: String,
    pub(crate) replacement: Option<TypeReplacementSpec<PlannedFamily>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedRecordType {
    pub(crate) full_name: String,
    pub(crate) model_name: String,
}

impl AsRef<str> for PlannedRecordType {
    fn as_ref(&self) -> &str {
        &self.full_name
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedResourceType {
    pub(crate) type_name: String,
    pub(crate) wire_type: Option<ExternalTypeSpec<PlannedFamily>>,
}

impl AsRef<str> for PlannedResourceType {
    fn as_ref(&self) -> &str {
        &self.type_name
    }
}

impl PlannedProtoType {
    pub(crate) fn full_name(&self) -> &str {
        match self {
            PlannedProtoType::Message(message) => &message.proto.full_name,
            PlannedProtoType::Enum(enumeration) => &enumeration.proto.full_name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn method(name: &str, api_omitted: &[GenerationTarget]) -> PlannedResourceMethod {
        PlannedResourceMethod {
            name: name.to_string(),
            doc: None,
            params: Vec::new(),
            result: None,
            varargs: None,
            api_omitted: api_omitted.iter().copied().collect(),
            sourced_params: BTreeMap::new(),
            binding: PlannedResourceMethodBindingSpec::Stub,
            implementations: BTreeMap::new(),
        }
    }

    fn method_names(resource: &PlannedResource, target: GenerationTarget) -> Vec<String> {
        resource
            .methods_for(target)
            .map(|method| method.name.clone())
            .collect()
    }

    #[test]
    fn a_target_drops_the_methods_and_the_close_that_it_omits() {
        let resource = PlannedResource {
            name: "stream".to_string(),
            doc: None,
            type_name: "Stream".to_string(),
            type_parameters: Vec::new(),
            fields: Vec::new(),
            methods: vec![
                method("append", &[GenerationTarget::Workflow]),
                method("close", &[GenerationTarget::Workflow]),
                method("read", &[]),
            ],
            close: Some("close".to_string()),
        };

        assert_eq!(
            method_names(&resource, GenerationTarget::Workflow),
            ["read"]
        );
        assert_eq!(resource.close_for(GenerationTarget::Workflow), None);
        assert_eq!(
            method_names(&resource, GenerationTarget::Client),
            ["append", "close", "read"]
        );
        assert_eq!(resource.close_for(GenerationTarget::Client), Some("close"));
    }

    #[test]
    fn a_target_leaves_out_the_parameters_that_it_takes_from_a_source() {
        let param = |name: &str| PlannedResourceField {
            name: name.to_string(),
            optional: false,
            kind: PlannedType::String,
            function: None,
        };
        let filled = |name: &str| RequestPlanField {
            field_name: name.to_string(),
            value: RequestPlan::Source(RequestPlanSource::MethodParam(name.to_string())),
        };
        let plan = |fields| PlannedResourceMethodBindingSpec::Operation {
            operation_name: "AppendRecords".to_string(),
            request_plan: RequestPlan::Construct {
                message_name: "AppendRecordsRequest".to_string(),
                fields,
            },
            direct_return: false,
        };
        let append = PlannedResourceMethod {
            params: vec![param("records"), param("producer"), param("store")],
            sourced_params: BTreeMap::from([(
                GenerationTarget::Workflow,
                BTreeSet::from(["producer".to_string(), "store".to_string()]),
            )]),
            binding: plan(vec![filled("records"), filled("producer"), filled("store")]),
            ..method("append", &[])
        };
        let resource = PlannedResource {
            name: "stream".to_string(),
            doc: None,
            type_name: "Stream".to_string(),
            type_parameters: Vec::new(),
            fields: vec![param("store")],
            methods: vec![append.clone()],
            close: None,
        };

        // The Workflow method has neither parameter. Its plan leaves `producer` to the source,
        // and takes `store` from the resource field that the parameter had the name of.
        let workflow = resource
            .methods_for(GenerationTarget::Workflow)
            .next()
            .unwrap();
        assert_eq!(workflow.params, [param("records")]);
        let store = RequestPlanField {
            field_name: "store".to_string(),
            value: RequestPlan::Source(RequestPlanSource::ResourceField("store".to_string())),
        };
        assert_eq!(workflow.binding, plan(vec![filled("records"), store]));
        // The client has no source for the fields, so its method is the declared one.
        let client = resource
            .methods_for(GenerationTarget::Client)
            .next()
            .unwrap();
        assert_eq!(*client, append);
    }
}
