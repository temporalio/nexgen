use std::collections::HashMap;
use std::error::Error;
use std::io::{self, Read, Write};
use std::path::PathBuf;

use nexgen::descriptors::DescriptorIndex;
use nexgen::generate_proto_definitions;
use nexgen::language::Language;
use nexgen::spec::{ApiSpec, ExternalTypeSpec, OperationSpec, ServiceSpec, Symbol, TypeSpec};
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, MethodDescriptor, ServiceDescriptor};
use prost_types::FileDescriptorSet;
use prost_types::compiler::{
    CodeGeneratorResponse,
    code_generator_response::{Feature, File},
};

// Keep proto_file as raw bytes until reflection decodes it. prost-types drops
// custom options when it decodes FileDescriptorProto into its generated struct.
#[derive(Message)]
struct PluginRequest {
    #[prost(string, repeated, tag = "1")]
    file_to_generate: Vec<String>,
    #[prost(string, optional, tag = "2")]
    parameter: Option<String>,
    #[prost(bytes = "bytes", repeated, tag = "15")]
    proto_file: Vec<prost::bytes::Bytes>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut bytes = Vec::new();
    io::stdin().read_to_end(&mut bytes)?;
    let request = PluginRequest::decode(prost::bytes::Bytes::from(bytes))?;
    let response = match generate(request) {
        Ok(files) => CodeGeneratorResponse {
            supported_features: Some(Feature::Proto3Optional as u64),
            file: files,
            ..Default::default()
        },
        Err(error) => CodeGeneratorResponse {
            error: Some(error.to_string()),
            ..Default::default()
        },
    };
    io::stdout().write_all(&response.encode_to_vec())?;
    Ok(())
}

fn generate(request: PluginRequest) -> Result<Vec<File>, Box<dyn Error>> {
    if request.parameter.as_deref() != Some("lang=go") {
        return Err("the nexgen plugin preview requires --nexgen_opt=lang=go".into());
    }

    let mut pool = DescriptorPool::new();
    for file in request.proto_file {
        // protoc sends imports before the files that depend on them.
        pool.decode_file_descriptor_proto(file)?;
    }
    let descriptors = DescriptorIndex::from_descriptor_set(FileDescriptorSet {
        file: pool.file_descriptor_protos().cloned().collect(),
    })?;
    let mut outputs = Vec::new();
    let mut output_sources = HashMap::new();
    let mut service_names = HashMap::new();
    let mut packages = HashMap::new();
    for input in &request.file_to_generate {
        let file = pool
            .get_file_by_name(input)
            .ok_or_else(|| format!("missing descriptor for {input}"))?;
        if file.services().next().is_none() {
            continue;
        }
        let source_path = PathBuf::from(input);
        if source_path.extension().and_then(|ext| ext.to_str()) != Some("proto") {
            return Err(format!("expected a .proto filename, got {input}").into());
        }
        let output_dir = source_path.with_file_name("nexus");
        let package = nexgen::generator::go_proto_binding_package(file.package_name());
        if let Some((previous_package, previous_input)) =
            packages.insert(output_dir.clone(), (package.clone(), input))
            && previous_package != package
        {
            return Err(format!(
                "Go directory {} would contain packages {previous_package} ({previous_input}) and {package} ({input})",
                output_dir.display()
            ).into());
        }
        let mut services = Vec::new();
        for service in file.services() {
            let identifier = nexgen::generator::go_field_name(service.name());
            let declaration = format!("{} in {input}", service.full_name());
            if let Some(previous) = service_names.insert(
                (output_dir.clone(), identifier.clone()),
                declaration.clone(),
            ) {
                return Err(format!(
                    "Go identifier {identifier} is shared by {previous} and {declaration}"
                )
                .into());
            }
            services.push(service_spec(service)?);
        }
        let spec = ApiSpec {
            module_path: Default::default(),
            data: (),
            version: "0.0.0".to_owned(),
            services,
            model_scope: None,
            types: Default::default(),
        };
        let generated =
            generate_proto_definitions(Language::Go, spec, &descriptors, source_path, &package)?;
        for (path, source) in generated.files {
            let name = output_dir
                .join(path)
                .iter()
                .map(|part| part.to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            if let Some(previous) = output_sources.insert(name.clone(), input) {
                return Err(format!("output {name} is shared by {previous} and {input}").into());
            }
            outputs.push(File {
                name: Some(name),
                content: Some(source),
                ..Default::default()
            });
        }
    }
    Ok(outputs)
}

fn service_spec(service: ServiceDescriptor) -> Result<ServiceSpec, Box<dyn Error>> {
    let operations = service
        .methods()
        .map(operation)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ServiceSpec {
        name: service.name().to_owned(),
        wire_name: nexus_wire_name(service.options(), "nexus.v1.service", service.full_name()),
        code_name: Default::default(),
        doc: Default::default(),
        namespace: Default::default(),
        facade: Default::default(),
        operations_class: Default::default(),
        endpoint: None,
        experimental: false,
        deprecated: false,
        delay_load_temporalio_workflow: false,
        operations,
        resources: Vec::new(),
        data: (),
    })
}

fn nexus_wire_name(options: DynamicMessage, extension_name: &str, default_name: &str) -> String {
    let name = options.extensions().find_map(|(extension, value)| {
        if extension.full_name() != extension_name {
            return None;
        }
        let name = value.as_message()?.get_field_by_name("name")?;
        name.as_str()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    });
    name.unwrap_or_else(|| default_name.to_owned())
}

fn operation(method: MethodDescriptor) -> Result<OperationSpec, Box<dyn Error>> {
    if method.is_client_streaming() || method.is_server_streaming() {
        return Err(format!(
            "{}: the nexgen plugin supports unary RPCs only",
            method.name()
        )
        .into());
    }
    Ok(OperationSpec {
        name: method.name().to_owned(),
        code_name: Default::default(),
        wire_name: nexus_wire_name(method.options(), "nexus.v1.operation", method.name()),
        experimental: false,
        deprecated: false,
        doc: Default::default(),
        return_doc: Default::default(),
        input: Some(proto_type(method.input().full_name())),
        output: Some(proto_type(method.output().full_name())),
        output_transform: None,
        poll: None,
        api_omitted: Default::default(),
        storage_target: Default::default(),
        context_propagation_header: Default::default(),
        serialization_context: Default::default(),
        data: (),
    })
}

fn proto_type(name: &str) -> TypeSpec {
    TypeSpec::External(ExternalTypeSpec::Proto(Symbol::new(name)))
}
