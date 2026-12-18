use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    process::{Command, Output},
};

use nexgen::protobuf::{operation_wire_name, service_wire_name};
use prost_reflect::DescriptorPool;

const RULE: &str = "NEXUS_OPERATION_NAME_NO_DELETE";
const LEGACY: &str = "nexus.v1";
const CANONICAL: &str = "nexusannotations.v1";
const DEFAULT_SERVICE: &str = "approvals.v1.ApprovalService";
const DEFAULT_OPERATION: &str = "GetApprovalStatus";
const PINNED_SERVICE: &str = "custom.approvals.v1.ApprovalService";
const PINNED_OPERATION: &str = "get-approval-status";

#[test]
#[ignore = "requires buf with Wasm check plugin support and go on PATH"]
fn wasm_checker_agrees_with_nexgen_on_published_names() {
    let root = tempfile::tempdir().unwrap();
    let plugin = root.path().join("buf-plugin-nexgen.wasm");
    assert_success(
        &Command::new("go")
            .args(["build", "-mod=readonly", "-o"])
            .arg(&plugin)
            .arg(".")
            .env("GOOS", "wasip1")
            .env("GOARCH", "wasm")
            .env("GOWORK", "off")
            .current_dir("tools/buf-plugin-nexgen")
            .output()
            .unwrap(),
    );

    for namespace in [LEGACY, CANONICAL] {
        let directory = root.path().join(namespace);
        let pinned = contract_source(namespace);
        let service_option =
            format!("  option ({namespace}.service).name = \"{PINNED_SERVICE}\";\n");
        let operation_option =
            format!("    option ({namespace}.operation).name = \"{PINNED_OPERATION}\";\n");
        let defaults = pinned
            .replace(&service_option, "")
            .replace(&operation_option, "");
        let rename =
            |source: &str| source.replace("rpc GetApprovalStatus(", "rpc ReadApprovalStatus(");
        let added = pinned.replace(
            "  rpc GetApprovalStatus(",
            "  rpc Extra(messages.v1.GetApprovalStatusRequest)\n      returns (messages.v1.GetApprovalStatusResponse);\n  rpc GetApprovalStatus(",
        );
        let cases = [
            (
                "default RPC rename",
                defaults.as_str(),
                rename(&defaults),
                Some((DEFAULT_SERVICE, DEFAULT_OPERATION)),
            ),
            ("pinned RPC rename", pinned.as_str(), rename(&pinned), None),
            (
                "pin the default names",
                &defaults,
                pinned
                    .replace(PINNED_SERVICE, DEFAULT_SERVICE)
                    .replace(PINNED_OPERATION, DEFAULT_OPERATION),
                None,
            ),
            (
                "pin a different operation name",
                &defaults,
                pinned.replace(&service_option, ""),
                Some((DEFAULT_SERVICE, DEFAULT_OPERATION)),
            ),
            (
                "edit operation override",
                &pinned,
                pinned.replace(PINNED_OPERATION, "read-approval-status"),
                Some((PINNED_SERVICE, PINNED_OPERATION)),
            ),
            (
                "edit service override",
                &pinned,
                pinned.replace(PINNED_SERVICE, "new-service-name"),
                Some((PINNED_SERVICE, PINNED_OPERATION)),
            ),
            (
                "remove operation override",
                &pinned,
                pinned.replace(&operation_option, ""),
                Some((PINNED_SERVICE, PINNED_OPERATION)),
            ),
            ("add an RPC", &pinned, added, None),
            (
                "empty overrides use defaults",
                &defaults,
                pinned
                    .replace(PINNED_SERVICE, "")
                    .replace(PINNED_OPERATION, ""),
                None,
            ),
        ];

        for (label, published, proposed, removed) in cases {
            assert_ne!(published, proposed, "{namespace}: {label}");
            write_contract(&directory.join("published"), namespace, published, &plugin);
            write_contract(&directory.join("current"), namespace, &proposed, &plugin);
            assert_breaking(&directory, label, removed);
        }

        // Both spellings collapse to GetApprovalStatus as an exported Go name.
        write_contract(
            &directory.join("published"),
            namespace,
            &defaults.replace("rpc GetApprovalStatus(", "rpc getApprovalStatus("),
            &plugin,
        );
        write_contract(&directory.join("current"), namespace, &defaults, &plugin);
        assert_breaking(
            &directory,
            "literal protobuf RPC spelling",
            Some((DEFAULT_SERVICE, "getApprovalStatus")),
        );
    }

    let migration = root.path().join("migration");
    let canonical = contract_source(CANONICAL);
    write_contract(
        &migration.join("published"),
        LEGACY,
        &contract_source(LEGACY),
        &plugin,
    );
    write_contract(
        &migration.join("current"),
        CANONICAL,
        &canonical.replace("rpc GetApprovalStatus(", "rpc ReadApprovalStatus("),
        &plugin,
    );
    assert_breaking(&migration, "migrate the annotation namespace", None);

    let tags = root.path().join("tags");
    let tagged = canonical.replace(
        "  rpc GetApprovalStatus(",
        "  option (nexusannotations.v1.service).tags = \"public\";\n  rpc GetApprovalStatus(",
    );
    write_contract(&tags.join("published"), CANONICAL, &tagged, &plugin);
    write_contract(&tags.join("current"), CANONICAL, &canonical, &plugin);
    assert_breaking(&tags, "remove a generation tag", None);
}

fn contract_source(namespace: &str) -> String {
    let (_, service) = include_str!("fixtures/protobuf/service_name.proto")
        .split_once("service ApprovalService")
        .unwrap();
    let annotation_path = namespace.replace('.', "/");
    let service = service.replace(LEGACY, namespace);
    format!(
        "syntax = \"proto3\";\npackage approvals.v1;\nimport \"messages/v1/approval_messages.proto\";\nimport \"{annotation_path}/options.proto\";\nservice ApprovalService{service}"
    )
}

fn write_contract(directory: &Path, namespace: &str, source: &str, plugin: &Path) {
    let messages = directory.join("messages/v1");
    let annotations = directory.join(namespace.replace('.', "/"));
    fs::create_dir_all(&messages).unwrap();
    fs::create_dir_all(&annotations).unwrap();
    fs::write(
        messages.join("approval_messages.proto"),
        include_str!("../samples/go/protobuf/proto/messages/v1/approval_messages.proto"),
    )
    .unwrap();
    fs::write(
        annotations.join("options.proto"),
        include_str!("fixtures/protobuf/nexusannotations/v1/options.proto")
            .replace(CANONICAL, namespace),
    )
    .unwrap();
    fs::write(directory.join("approval.proto"), source).unwrap();
    let plugin = serde_json::to_string(plugin).unwrap();
    fs::write(
        directory.join("buf.yaml"),
        format!("version: v2\nbreaking:\n  use:\n    - {RULE}\nplugins:\n  - plugin: {plugin}\n"),
    )
    .unwrap();
}

fn resolved_names(directory: &Path) -> BTreeSet<(String, String)> {
    let output = Command::new("buf")
        .args(["build", "--as-file-descriptor-set", "-o", "-#format=binpb"])
        .current_dir(directory)
        .output()
        .unwrap();
    assert_success(&output);
    let pool = DescriptorPool::decode(output.stdout.as_slice()).unwrap();
    let file = pool.get_file_by_name("approval.proto").unwrap();
    let mut names = BTreeSet::new();
    for service in file.services() {
        let name = service_wire_name(&service);
        for method in service.methods() {
            names.insert((name.clone(), operation_wire_name(&method)));
        }
    }
    names
}

fn assert_breaking(directory: &Path, label: &str, removed: Option<(&str, &str)>) {
    let published = resolved_names(&directory.join("published"));
    let current = resolved_names(&directory.join("current"));
    let expected: Vec<_> = removed
        .map(|(service, operation)| (service.to_owned(), operation.to_owned()))
        .into_iter()
        .collect();
    assert_eq!(
        published.difference(&current).cloned().collect::<Vec<_>>(),
        expected,
        "nexgen resolved names for {label} in {}",
        directory.display(),
    );

    let output = Command::new("buf")
        .args([
            "breaking",
            "current",
            "--against",
            "published",
            "--error-format=json",
        ])
        .current_dir(directory)
        .output()
        .unwrap();
    if let Some((service, operation)) = removed {
        assert_eq!(output.status.code(), Some(100), "{label}: {output:?}");
        let diagnostic: serde_json::Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{label}: {error}: {output:?}"));
        assert_eq!(diagnostic["type"], RULE, "{label}");
        assert_eq!(diagnostic["path"], "current/approval.proto", "{label}");
        assert_eq!(
            diagnostic["message"],
            format!("Published Nexus operation {service}/{operation} was removed."),
            "{label}",
        );
    } else {
        assert!(output.status.success(), "{label}: {output:?}");
    }
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
