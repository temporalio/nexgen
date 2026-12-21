//! Nexus annotations on protobuf service and method descriptors.

use prost_reflect::{DynamicMessage, MethodDescriptor, ServiceDescriptor, Value};

const SERVICE_ANNOTATION: &str = "nexusannotations.v1.service";
const OPERATION_ANNOTATION: &str = "nexusannotations.v1.operation";

pub fn service_wire_name(service: &ServiceDescriptor) -> String {
    wire_name(service.options(), SERVICE_ANNOTATION, service.full_name())
}

pub fn operation_wire_name(method: &MethodDescriptor) -> String {
    wire_name(method.options(), OPERATION_ANNOTATION, method.name())
}

pub fn service_tags(service: &ServiceDescriptor) -> Vec<String> {
    tags(service.options(), SERVICE_ANNOTATION)
}

pub fn operation_tags(method: &MethodDescriptor) -> Vec<String> {
    tags(method.options(), OPERATION_ANNOTATION)
}

fn wire_name(options: DynamicMessage, extension: &str, default: &str) -> String {
    annotation(&options, extension)
        .and_then(|annotation| {
            let name = annotation.get_field_by_name("name")?;
            name.as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| default.to_owned())
}

fn tags(options: DynamicMessage, extension: &str) -> Vec<String> {
    annotation(&options, extension)
        .and_then(|annotation| {
            let tags = annotation.get_field_by_name("tags")?;
            Some(
                tags.as_list()?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            )
        })
        .unwrap_or_default()
}

fn annotation<'a>(options: &'a DynamicMessage, name: &str) -> Option<&'a DynamicMessage> {
    let (_, value) = options
        .extensions()
        .find(|(extension, _)| extension.full_name() == name)?;
    value.as_message()
}
