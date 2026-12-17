use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::io::{self, Read, Write};
use std::path::PathBuf;

use nexgen::descriptors::DescriptorIndex;
use nexgen::generate_proto_definitions;
use nexgen::language::Language;
use nexgen::protobuf::{operation_tags, operation_wire_name, service_tags, service_wire_name};
use nexgen::spec::{ApiSpec, ExternalTypeSpec, OperationSpec, ServiceSpec, Symbol, TypeSpec};
use prost::Message;
use prost_reflect::{DescriptorPool, MethodDescriptor, ServiceDescriptor};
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

struct PluginOptions {
    language: Language,
    services: TagFilter,
    operations: TagFilter,
}

impl PluginOptions {
    fn parse(parameter: &str) -> Result<Self, Box<dyn Error>> {
        let mut language = None;
        let mut services = TagFilter::default();
        let mut operations = TagFilter::default();
        for option in parameter.split(',').filter(|option| !option.is_empty()) {
            let (key, value) = option
                .split_once('=')
                .ok_or_else(|| format!("expected nexgen plugin option {option} to have a value"))?;
            let tags = match key {
                "lang" if value == "go" => {
                    language = Some(Language::Go);
                    continue;
                }
                "lang" => {
                    return Err("the nexgen plugin preview requires --nexgen_opt=lang=go".into());
                }
                "include-service-tags" => &mut services.include,
                "exclude-service-tags" => &mut services.exclude,
                "include-operation-tags" => &mut operations.include,
                "exclude-operation-tags" => &mut operations.exclude,
                _ => return Err(format!("unknown nexgen plugin option: {key}").into()),
            };
            tags.insert(value.to_owned());
        }
        Ok(Self {
            language: language.ok_or("the nexgen plugin preview requires --nexgen_opt=lang=go")?,
            services,
            operations,
        })
    }

    fn is_filtering(&self) -> bool {
        !self.services.is_empty() || !self.operations.is_empty()
    }
}

#[derive(Default)]
struct TagFilter {
    include: HashSet<String>,
    exclude: HashSet<String>,
}

impl TagFilter {
    fn is_empty(&self) -> bool {
        self.include.is_empty() && self.exclude.is_empty()
    }

    fn matches(&self, tags: &[String]) -> bool {
        (self.include.is_empty() || tags.iter().any(|tag| self.include.contains(tag)))
            && !tags.iter().any(|tag| self.exclude.contains(tag))
    }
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
    let options = PluginOptions::parse(request.parameter.as_deref().unwrap_or_default())?;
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
        // Filter before lowering to ApiSpec or reserving Go output names.
        let selected: Vec<_> = file
            .services()
            .filter(|service| {
                options.services.is_empty() || options.services.matches(&service_tags(service))
            })
            .filter_map(|service| {
                let methods: Vec<_> = service
                    .methods()
                    .filter(|method| {
                        options.operations.is_empty()
                            || options.operations.matches(&operation_tags(method))
                    })
                    .collect();
                (!methods.is_empty() || !options.is_filtering()).then_some((service, methods))
            })
            .collect();
        if selected.is_empty() {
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
        for (service, methods) in selected {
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
            services.push(service_spec(service, methods)?);
        }
        let spec = ApiSpec {
            module_path: Default::default(),
            data: (),
            version: "0.0.0".to_owned(),
            services,
            model_scope: None,
            types: Default::default(),
        };
        let generated = generate_proto_definitions(
            options.language,
            spec,
            &descriptors,
            source_path,
            &package,
        )?;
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

fn service_spec(
    service: ServiceDescriptor,
    methods: Vec<MethodDescriptor>,
) -> Result<ServiceSpec, Box<dyn Error>> {
    let operations = methods
        .into_iter()
        .map(operation)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ServiceSpec {
        name: service.name().to_owned(),
        wire_name: service_wire_name(&service),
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
        wire_name: operation_wire_name(&method),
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
