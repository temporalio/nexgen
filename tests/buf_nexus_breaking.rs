use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use nexgen::protobuf::{operation_wire_name, service_wire_name};
use prost::{Message, Name};
use prost_reflect::DescriptorPool;
use prost_types::Any;

#[path = "../src/bin/buf-plugin-nexgen/protocol.rs"]
mod protocol;

use protocol::buf::plugin::{
    check::v1::{CheckRequest, ListRulesResponse, RuleType},
    descriptor::v1::FileDescriptor,
};
use protocol::pluginrpc::v1::{Code, Request, Response, Spec};

const RULE: &str = "NEXUS_OPERATION_NAME_NO_DELETE";
const DEFAULT_SERVICE: &str = "test.nexus.v1.ApprovalService";
const DEFAULT_OPERATION: &str = "GetApprovalStatus";
const PINNED_SERVICE: &str = "custom.approvals.v1.ApprovalService";
const PINNED_OPERATION: &str = "get-approval-status";
const RUST_PLUGIN: &str = env!("CARGO_BIN_EXE_buf-plugin-nexgen");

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
    assert_checker_agrees_with_nexgen(root.path(), &plugin);
}

#[test]
#[ignore = "requires buf on PATH"]
fn rust_checker_agrees_with_nexgen_on_published_names() {
    let root = tempfile::tempdir().unwrap();
    let plugin = std::env::var_os("NEXGEN_TEST_BUF_PLUGIN_WASM")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(RUST_PLUGIN))
        .canonicalize()
        .unwrap();
    assert_checker_agrees_with_nexgen(root.path(), &plugin);
}

fn assert_checker_agrees_with_nexgen(root: &Path, plugin: &Path) {
    let pinned = include_str!("fixtures/protobuf/service_name.proto");
    let service_option =
        format!("  option (nexusannotations.v1.service).name = \"{PINNED_SERVICE}\";\n");
    let operation_option =
        format!("    option (nexusannotations.v1.operation).name = \"{PINNED_OPERATION}\";\n");
    let implicit_operation = pinned.replace(&operation_option, "");
    let defaults = implicit_operation.replace(&service_option, "");
    let rename = |source: &str| source.replace("rpc GetApprovalStatus(", "rpc ReadApprovalStatus(");
    let added = pinned.replace(
        "  rpc GetApprovalStatus(",
        "  rpc Extra(messages.v1.GetApprovalStatusRequest)\n      returns (messages.v1.GetApprovalStatusResponse);\n  rpc GetApprovalStatus(",
    );
    let lowercase = defaults.replace("rpc GetApprovalStatus(", "rpc getApprovalStatus(");
    let tagged = pinned.replace(
        "  rpc GetApprovalStatus(",
        "  option (nexusannotations.v1.service).tags = \"public\";\n  rpc GetApprovalStatus(",
    );
    let cases = [
        (
            "default RPC rename",
            defaults.as_str(),
            rename(&defaults),
            Some((DEFAULT_SERVICE, DEFAULT_OPERATION)),
        ),
        ("pinned RPC rename", pinned, rename(pinned), None),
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
            "rename an unpinned RPC in a pinned service",
            &implicit_operation,
            rename(&implicit_operation),
            Some((PINNED_SERVICE, DEFAULT_OPERATION)),
        ),
        (
            "pin the default operation in a pinned service",
            &implicit_operation,
            pinned.replace(PINNED_OPERATION, DEFAULT_OPERATION),
            None,
        ),
        (
            "pin a different operation name in a pinned service",
            &implicit_operation,
            pinned.to_owned(),
            Some((PINNED_SERVICE, DEFAULT_OPERATION)),
        ),
        (
            "edit operation override",
            pinned,
            pinned.replace(PINNED_OPERATION, "read-approval-status"),
            Some((PINNED_SERVICE, PINNED_OPERATION)),
        ),
        (
            "edit service override",
            pinned,
            pinned.replace(PINNED_SERVICE, "new-service-name"),
            Some((PINNED_SERVICE, PINNED_OPERATION)),
        ),
        (
            "remove operation override",
            pinned,
            pinned.replace(&operation_option, ""),
            Some((PINNED_SERVICE, PINNED_OPERATION)),
        ),
        ("add an RPC", pinned, added, None),
        (
            "empty overrides use defaults",
            &defaults,
            pinned
                .replace(PINNED_SERVICE, "")
                .replace(PINNED_OPERATION, ""),
            None,
        ),
        (
            "literal protobuf RPC spelling",
            &lowercase,
            defaults.clone(),
            Some((DEFAULT_SERVICE, "getApprovalStatus")),
        ),
        ("remove a generation tag", &tagged, pinned.to_owned(), None),
    ];

    for (label, published, proposed, removed) in cases {
        assert_ne!(published, proposed, "{label}");
        write_contract(&root.join("published"), published, plugin);
        write_contract(&root.join("current"), &proposed, plugin);
        assert_breaking(root, label, removed);
    }
}

fn write_contract(directory: &Path, source: &str, plugin: &Path) {
    let messages = directory.join("messages/v1");
    let annotations = directory.join("nexusannotations/v1");
    fs::create_dir_all(&messages).unwrap();
    fs::create_dir_all(&annotations).unwrap();
    fs::write(
        messages.join("approval_messages.proto"),
        include_str!("../samples/go/protobuf/proto/messages/v1/approval_messages.proto"),
    )
    .unwrap();
    fs::write(
        annotations.join("options.proto"),
        include_str!("fixtures/protobuf/nexusannotations/v1/options.proto"),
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

#[test]
fn plugin_supports_binary_discovery() {
    let version = Command::new(RUST_PLUGIN)
        .arg("--protocol")
        .output()
        .unwrap();
    assert_success(&version);
    assert_eq!(version.stdout, b"1\n");

    let output = Command::new(RUST_PLUGIN)
        .args(["--spec", "--format=binary"])
        .output()
        .unwrap();
    assert_success(&output);
    let spec = Spec::decode(output.stdout.as_slice()).unwrap();
    let methods: Vec<_> = spec
        .procedures
        .iter()
        .map(|procedure| procedure.path.as_str())
        .collect();
    assert_eq!(
        methods,
        [
            "/buf.plugin.check.v1.CheckService/Check",
            "/buf.plugin.check.v1.CheckService/ListRules",
            "/buf.plugin.check.v1.CheckService/ListCategories",
        ]
    );

    let response = run_rpc("list-rules", &[]);
    assert_eq!(run_rpc(methods[1], &[]), response);
    assert_eq!(run_rpc("/ListRules", &[]), response);
    assert!(response.error.is_none());
    let value = response.value.unwrap();
    assert!(
        value
            .type_url
            .ends_with("/buf.plugin.check.v1.ListRulesResponse")
    );
    let rules = ListRulesResponse::decode(value.value.as_slice())
        .unwrap()
        .rules;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].id, RULE);
    assert_eq!(rules[0].r#type, RuleType::Breaking as i32);
}

#[test]
fn plugin_rejects_the_json_transport() {
    for args in [
        ["--spec", "--format", "json"].as_slice(),
        &["--spec", "--format=json"],
    ] {
        let result = Command::new(RUST_PLUGIN).args(args).output().unwrap();
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("unsupported PluginRPC format"));
    }
}

#[test]
fn plugin_rejects_malformed_command_paths() {
    for invocation in [
        "/buf.plugin.check.v1.CheckServicecheck",
        "/buf.plugin.check.v1.CheckService--spec",
    ] {
        let result = Command::new(RUST_PLUGIN)
            .arg(invocation)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!result.status.success(), "accepted {invocation}");
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("unknown Buf PluginRPC command"));
    }
}

#[test]
fn malformed_checks_return_binary_protocol_errors() {
    let missing_descriptor = Request {
        value: Some(Any {
            type_url: format!("type.googleapis.com/{}", CheckRequest::full_name()),
            value: CheckRequest {
                file_descriptors: vec![FileDescriptor::default()],
                rule_ids: vec![RULE.to_owned()],
                ..Default::default()
            }
            .encode_to_vec(),
        }),
    };
    for (request, message) in [
        ([0x0a, 0x02, 0xff].as_slice(), "failed to decode"),
        (
            &missing_descriptor.encode_to_vec(),
            "missing file_descriptor_proto",
        ),
    ] {
        let response = run_rpc("check", request);
        assert!(response.value.is_none());
        let error = response.error.unwrap();
        assert_eq!(error.code, Code::InvalidArgument as i32);
        assert!(error.message.contains(message), "{error:?}");
    }
}

fn run_rpc(command: &str, request: &[u8]) -> Response {
    let mut child = Command::new(RUST_PLUGIN)
        .args([command, "--format", "binary"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(request).unwrap();
    let output = child.wait_with_output().unwrap();
    assert_success(&output);
    Response::decode(output.stdout.as_slice()).unwrap()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
