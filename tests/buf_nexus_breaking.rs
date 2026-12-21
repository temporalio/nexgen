use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use prost::{Message, Name};
use prost_types::Any;

#[path = "../src/bin/buf-plugin-nexgen/protocol.rs"]
mod protocol;

use protocol::buf::plugin::{
    check::v1::{CheckRequest, ListRulesResponse, RuleType},
    descriptor::v1::FileDescriptor,
};
use protocol::pluginrpc::v1::{Code, Request, Response, Spec};

const RULE_ID: &str = "NEXUS_OPERATION_NAME_NO_DELETE";
const PINNED_OPERATION: &str = "get-approval-status";
const SERVICE_NAME: &str = "custom.approvals.v1.ApprovalService";
const PLUGIN: &str = env!("CARGO_BIN_EXE_buf-plugin-nexgen");

#[test]
#[ignore = "requires buf on PATH"]
fn buf_checks_resolved_nexus_names_against_the_baseline() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let plugin = std::env::var_os("NEXGEN_TEST_BUF_PLUGIN_WASM")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(PLUGIN))
        .canonicalize()
        .unwrap();
    let pinned = include_str!("fixtures/protobuf/service_name.proto");
    let name_option =
        format!("    option (nexusannotations.v1.operation).name = \"{PINNED_OPERATION}\";\n");
    let implicit = pinned.replace(&name_option, "");
    let rename = |source: &str| source.replace("rpc GetApprovalStatus(", "rpc ReadApprovalStatus(");
    let (service, final_brace) = pinned.rsplit_once('}').unwrap();
    let additional_operation = format!(
        "{service}  rpc Extra(messages.v1.GetApprovalStatusRequest)\n      returns (messages.v1.GetApprovalStatusResponse);\n}}{final_brace}",
    );

    let cases = [
        (
            "implicit RPC rename",
            implicit.as_str(),
            rename(&implicit),
            Some("GetApprovalStatus"),
        ),
        ("pinned RPC rename", pinned, rename(pinned), None),
        (
            "add a pin that matches the default",
            &implicit,
            pinned.replace(PINNED_OPERATION, "GetApprovalStatus"),
            None,
        ),
        (
            "add a pin that changes the default",
            &implicit,
            pinned.to_owned(),
            Some("GetApprovalStatus"),
        ),
        (
            "edit an operation annotation",
            pinned,
            pinned.replace(PINNED_OPERATION, "read-approval-status"),
            Some(PINNED_OPERATION),
        ),
        (
            "edit a service annotation",
            pinned,
            pinned.replace(SERVICE_NAME, "new-service-name"),
            Some(PINNED_OPERATION),
        ),
        (
            "remove an operation annotation",
            pinned,
            implicit.clone(),
            Some(PINNED_OPERATION),
        ),
        ("add an RPC", pinned, additional_operation, None),
    ];

    for (label, baseline, proposed, removed) in cases {
        assert_ne!(baseline, &proposed, "{label} must change the input");
        let published = root.join("published");
        let current = root.join("current");
        write_contract(&published, baseline, &plugin);
        write_contract(&current, &proposed, &plugin);
        let result = Command::new("buf")
            .args([
                "breaking",
                "current",
                "--against",
                "published",
                "--error-format=json",
            ])
            .current_dir(root)
            .output()
            .unwrap();

        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        if let Some(operation) = removed {
            assert_eq!(result.status.code(), Some(100), "{label}: {stdout}{stderr}");
            let annotation: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
            assert_eq!(annotation["type"], RULE_ID, "{label}");
            assert_eq!(
                annotation["message"],
                format!("Published Nexus operation {SERVICE_NAME}/{operation} was removed."),
                "{label}",
            );
        } else {
            assert_success(&result);
        }
    }
}

#[test]
fn plugin_supports_binary_discovery() {
    let version = Command::new(PLUGIN).arg("--protocol").output().unwrap();
    assert_success(&version);
    assert_eq!(version.stdout, b"1\n");

    let output = Command::new(PLUGIN)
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
    assert_eq!(rules[0].id, RULE_ID);
    assert_eq!(rules[0].r#type, RuleType::Breaking as i32);
}

#[test]
fn plugin_rejects_the_json_transport() {
    for args in [
        ["--spec", "--format", "json"].as_slice(),
        &["--spec", "--format=json"],
    ] {
        let result = Command::new(PLUGIN).args(args).output().unwrap();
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
        let result = Command::new(PLUGIN)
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
                rule_ids: vec![RULE_ID.to_owned()],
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
    let mut child = Command::new(PLUGIN)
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
        format!(
            "version: v2\nbreaking:\n  use:\n    - {RULE_ID}\nplugins:\n  - plugin: {plugin}\n"
        ),
    )
    .unwrap();
}
