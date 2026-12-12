use std::error::Error;
use std::io::{self, Read, Write};

use nexgen::descriptors::DescriptorIndex;
use nexgen::generate_proto_definitions;
use nexgen::language::Language;
use nexgen::spec::{ApiSpec, ExternalTypeSpec, OperationSpec, ServiceSpec, Symbol, TypeSpec};
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, MethodDescriptor};
use prost_types::FileDescriptorSet;
use prost_types::compiler::{
    CodeGeneratorResponse,
    code_generator_response::{Feature, File},
};

const PACKAGE: &str = "bindings";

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
    let mut services = pool.services().filter(|service| {
        request
            .file_to_generate
            .iter()
            .any(|name| service.parent_file_descriptor_proto().name() == name)
    });
    let service = services
        .next()
        .ok_or("expected a service in a .proto file passed to protoc")?;
    if services.next().is_some() {
        return Err("the nexgen plugin preview supports one service per invocation".into());
    }
    let source_path = std::path::PathBuf::from(service.parent_file_descriptor_proto().name());
    if source_path
        .extension()
        .and_then(|extension| extension.to_str())
        != Some("proto")
    {
        return Err("expected the service input file to have a .proto filename".into());
    }
    let operations = service
        .methods()
        .map(operation)
        .collect::<Result<Vec<_>, _>>()?;
    let spec = ApiSpec {
        module_path: Default::default(),
        data: (),
        version: "0.0.0".to_owned(),
        services: vec![ServiceSpec {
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
        }],
        model_scope: None,
        types: Default::default(),
    };
    let descriptors = DescriptorIndex::from_descriptor_set(FileDescriptorSet {
        file: pool.file_descriptor_protos().cloned().collect(),
    })?;
    let generated =
        generate_proto_definitions(Language::Go, spec, &descriptors, source_path, PACKAGE)?;
    Ok(generated
        .files
        .into_iter()
        .map(|(path, source)| File {
            name: Some(format!(
                "{PACKAGE}/{}",
                path.iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            )),
            content: Some(source),
            ..Default::default()
        })
        .collect())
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
