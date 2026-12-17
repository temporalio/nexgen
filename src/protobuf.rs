//! Nexus annotations on protobuf service and method descriptors.

use prost_reflect::{DynamicMessage, MethodDescriptor, ServiceDescriptor, Value};

const SERVICE_ANNOTATIONS: [&str; 2] = ["nexusannotations.v1.service", "nexus.v1.service"];
const OPERATION_ANNOTATIONS: [&str; 2] = ["nexusannotations.v1.operation", "nexus.v1.operation"];

pub fn service_wire_name(service: &ServiceDescriptor) -> String {
    wire_name(service.options(), SERVICE_ANNOTATIONS, service.full_name())
}

pub fn operation_wire_name(method: &MethodDescriptor) -> String {
    wire_name(method.options(), OPERATION_ANNOTATIONS, method.name())
}

pub fn service_tags(service: &ServiceDescriptor) -> Vec<String> {
    tags(service.options(), SERVICE_ANNOTATIONS)
}

pub fn operation_tags(method: &MethodDescriptor) -> Vec<String> {
    tags(method.options(), OPERATION_ANNOTATIONS)
}

fn wire_name(options: DynamicMessage, extensions: [&'static str; 2], default: &str) -> String {
    annotations(&options, extensions)
        .find_map(|annotation| {
            let name = annotation.get_field_by_name("name")?;
            name.as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| default.to_owned())
}

fn tags(options: DynamicMessage, extensions: [&'static str; 2]) -> Vec<String> {
    annotations(&options, extensions)
        .find_map(|annotation| {
            let tags = annotation.get_field_by_name("tags")?;
            let tags: Vec<_> = tags
                .as_list()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            (!tags.is_empty()).then_some(tags)
        })
        .unwrap_or_default()
}

fn annotations<'a>(
    options: &'a DynamicMessage,
    extensions: [&'static str; 2],
) -> impl Iterator<Item = &'a DynamicMessage> {
    // The original preview used nexus.v1. Prefer the published schema when
    // values from both namespaces are available.
    extensions.into_iter().filter_map(move |name| {
        let (_, value) = options
            .extensions()
            .find(|(extension, _)| extension.full_name() == name)?;
        value.as_message()
    })
}
