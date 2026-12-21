mod buf_check;
mod protocol;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;

use nexgen::protobuf::{operation_wire_name, service_wire_name};
use prost_reflect::FileDescriptor;

use buf_check::{Annotation, FileLocation, RuleSpec};

const RULE_ID: &str = "NEXUS_OPERATION_NAME_NO_DELETE";

fn main() -> Result<(), Box<dyn Error>> {
    buf_check::run(
        RuleSpec::breaking(
            RULE_ID,
            "Checks that published Nexus service and operation names are preserved.",
        ),
        check_nexus_names,
    )
}

fn check_nexus_names(current: &[FileDescriptor], baseline: &[FileDescriptor]) -> Vec<Annotation> {
    let current = Contract::from_files(current);
    let previous = Contract::from_files(baseline);
    previous
        .operations
        .into_iter()
        .filter(|(route, _)| !current.operations.contains_key(route))
        .map(|(NexusRoute { service, operation }, previous)| Annotation {
            rule_id: RULE_ID.to_owned(),
            message: format!("Published Nexus operation {service}/{operation} was removed."),
            file_location: current
                .file_names
                .contains(&previous.file_name)
                .then(|| FileLocation {
                    file_name: previous.file_name.clone(),
                    ..Default::default()
                }),
            against_file_location: Some(previous),
        })
        .collect()
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct NexusRoute {
    service: String,
    operation: String,
}

struct Contract {
    file_names: BTreeSet<String>,
    operations: BTreeMap<NexusRoute, FileLocation>,
}

impl Contract {
    fn from_files(files: &[FileDescriptor]) -> Self {
        let mut file_names = BTreeSet::new();
        let mut operations = BTreeMap::new();
        for descriptor in files {
            let name = descriptor.name();
            file_names.insert(name.to_owned());
            for service in descriptor.services() {
                let service_name = service_wire_name(&service);
                for method in service.methods() {
                    if method.is_client_streaming() || method.is_server_streaming() {
                        continue;
                    }
                    operations.insert(
                        NexusRoute {
                            service: service_name.clone(),
                            operation: operation_wire_name(&method),
                        },
                        FileLocation {
                            file_name: name.to_owned(),
                            source_path: method.path().to_vec(),
                            ..Default::default()
                        },
                    );
                }
            }
        }
        Self {
            file_names,
            operations,
        }
    }
}
