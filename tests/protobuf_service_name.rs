use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn generate(output: &Path, inputs: &[&str]) -> Output {
    Command::new("protoc")
        .arg("-I")
        .arg(output)
        .args([
            "-I",
            "tests/fixtures/protobuf",
            "-I",
            "samples/go/protobuf/proto",
        ])
        .arg(concat!(
            "--plugin=protoc-gen-nexgen=",
            env!("CARGO_BIN_EXE_protoc-gen-nexgen")
        ))
        .arg(format!("--nexgen_out={}", output.display()))
        .arg("--nexgen_opt=lang=go")
        .args(inputs)
        .output()
        .unwrap()
}

#[test]
#[ignore = "requires protoc on PATH"]
fn service_and_operation_wire_names_respect_defaults_and_overrides() {
    let output = tempfile::tempdir().unwrap();
    // Both inputs declare ApprovalService, in distinct Go directories.
    let result = generate(
        output.path(),
        &["service_name.proto", "approvals/v1/approval.proto"],
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let read = |name| fs::read_to_string(output.path().join(name)).unwrap();
    let explicit = read("nexus/service_name.pb.go");
    assert!(explicit.contains("var ApprovalService = struct {"));
    assert!(explicit.contains("ServiceName: \"custom.approvals.v1.ApprovalService\","));
    assert!(explicit.contains("GetApprovalStatus: nexus.NewOperationReference"));
    assert!(explicit.contains(r#"]("get-approval-status"),"#));
    let default = read("approvals/v1/nexus/approval.pb.go");
    assert!(default.contains(r#"ServiceName: "approvals.v1.ApprovalService","#));
    assert!(default.contains(r#"]("GetApprovalStatus"),"#));
}

#[test]
#[ignore = "requires protoc on PATH"]
fn groups_target_services_and_skips_imports_and_message_only_files() {
    let output = tempfile::tempdir().unwrap();
    let result = generate(
        output.path(),
        &[
            "multiple_services.proto",
            "approvals/v1/approval.proto",
            "messages/v1/approval_messages.proto",
        ],
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let dir = output.path();
    assert_eq!(fs::read_dir(dir.join("nexus")).unwrap().count(), 1);
    assert_eq!(
        fs::read_dir(dir.join("approvals/v1/nexus"))
            .unwrap()
            .count(),
        1
    );
    assert!(!dir.join("messages").exists());
    let multi = fs::read_to_string(dir.join("nexus/multiple_services.pb.go")).unwrap();
    assert!(multi.contains("var ReviewService = struct {"));
    assert!(multi.contains("var QueueService = struct {"));
    assert_eq!(
        multi
            .matches("GetStatus: nexus.NewOperationReference")
            .count(),
        2
    );
    assert!(multi.contains(r#"ServiceName: "reviews","#));
    assert!(multi.contains(r#"ServiceName: "status.v1.QueueService","#));
    assert!(!multi.contains("var ApprovalService"));
    let single = fs::read_to_string(dir.join("approvals/v1/nexus/approval.pb.go")).unwrap();
    assert!(single.contains("var ApprovalService"));
    assert!(!single.contains("var QueueService"));
}

#[test]
#[ignore = "requires protoc on PATH"]
fn collisions_fail_without_writing_partial_bindings() {
    let output = tempfile::tempdir().unwrap();
    for (inputs, diagnostics) in [
        (
            ["service_name.proto", "conflicting_service.proto"],
            [
                "Go identifier ApprovalService",
                "test.nexus.v1.ApprovalService",
                "other.nexus.v2.ApprovalService",
            ],
        ),
        (
            ["service_name.proto", "multiple_services.proto"],
            [
                "Go directory nexus",
                "nexusnexus (service_name.proto)",
                "statusnexus (multiple_services.proto)",
            ],
        ),
    ] {
        let result = generate(output.path(), &inputs);
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        for part in diagnostics {
            assert!(error.contains(part), "{error}");
        }
        assert!(!output.path().join("nexus").exists());
    }
}
