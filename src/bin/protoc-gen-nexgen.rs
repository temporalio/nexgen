use std::error::Error;
use std::io::{self, Read, Write};

use nexgen::descriptors::DescriptorIndex;
use nexgen::generate_go_definitions;
use nexgen::spec::{ApiSpec, ExternalTypeSpec, OperationSpec, ServiceSpec, Symbol, TypeSpec};
use prost::Message;
use prost_types::compiler::{
    CodeGeneratorRequest, CodeGeneratorResponse,
    code_generator_response::{Feature, File},
};
use prost_types::{FileDescriptorSet, MethodDescriptorProto};

const GO_PACKAGE: &str = "bindings";

fn main() -> Result<(), Box<dyn Error>> {
    let mut bytes = Vec::new();
    io::stdin().read_to_end(&mut bytes)?;
    let request = CodeGeneratorRequest::decode(bytes.as_slice())?;
    let response = match generate(request) {
        Ok(file) => CodeGeneratorResponse {
            supported_features: Some(Feature::Proto3Optional as u64),
            file: vec![file],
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

fn generate(request: CodeGeneratorRequest) -> Result<File, Box<dyn Error>> {
    if request.parameter.as_deref() != Some("lang=go") {
        return Err("the nexgen plugin preview requires --nexgen_opt=lang=go".into());
    }

    let files = FileDescriptorSet {
        file: request.proto_file,
    };
    let mut services = files
        .file
        .iter()
        .filter(|file| {
            request
                .file_to_generate
                .iter()
                .any(|name| file.name() == name)
        })
        .flat_map(|file| file.service.iter().map(move |service| (file, service)));
    let (file, service) = services
        .next()
        .ok_or("expected a service in a .proto file passed to protoc")?;
    if services.next().is_some() {
        return Err("the nexgen plugin preview supports one service per invocation".into());
    }
    let basename = file
        .name()
        .rsplit('/')
        .next()
        .and_then(|name| name.strip_suffix(".proto"))
        .filter(|name| !name.is_empty())
        .ok_or("expected the service input file to have a .proto filename")?;
    let output_name = format!("{GO_PACKAGE}/{basename}_nexus.pb.go");
    let operations = service
        .method
        .iter()
        .map(operation)
        .collect::<Result<Vec<_>, _>>()?;
    let spec = ApiSpec {
        module_path: Default::default(),
        data: (),
        version: "0.0.0".to_owned(),
        services: vec![ServiceSpec {
            name: service.name().to_owned(),
            wire_name: service.name().to_owned(),
            code_name: Default::default(),
            doc: Default::default(),
            namespace: Default::default(),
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
    let descriptors = DescriptorIndex::from_descriptor_set(files)?;
    let generated = generate_go_definitions(spec, &descriptors, GO_PACKAGE)?;
    if generated.files.len() != 1 {
        return Err("expected a single generated Go file".into());
    }
    let source = generated.files.into_values().next().expect("one file");
    Ok(File {
        name: Some(output_name),
        content: Some(source),
        ..Default::default()
    })
}

fn operation(method: &MethodDescriptorProto) -> Result<OperationSpec, Box<dyn Error>> {
    if method.client_streaming() || method.server_streaming() {
        return Err(format!(
            "{}: the nexgen plugin supports unary RPCs only",
            method.name()
        )
        .into());
    }
    Ok(OperationSpec {
        name: method.name().to_owned(),
        code_name: Default::default(),
        wire_name: method.name().to_owned(),
        experimental: false,
        deprecated: false,
        doc: Default::default(),
        return_doc: Default::default(),
        input: Some(proto_type(method.input_type())),
        output: Some(proto_type(method.output_type())),
        output_transform: None,
        serialization_context: Default::default(),
        data: (),
    })
}

fn proto_type(name: &str) -> TypeSpec {
    TypeSpec::External(ExternalTypeSpec::Proto(Symbol::new(
        name.trim_start_matches('.'),
    )))
}
