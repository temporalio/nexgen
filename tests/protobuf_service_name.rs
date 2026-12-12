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
    // Both inputs declare ApprovalService; generate separately to test each naming policy.
    for input in ["service_name.proto", "approvals/v1/approval.proto"] {
        let result = generate(output.path(), &[input]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let read = |name| fs::read_to_string(output.path().join("bindings").join(name)).unwrap();
    let explicit = read("service_name_nexus.pb.go");
    assert!(explicit.contains("var ApprovalService = struct {"));
    assert!(explicit.contains("ServiceName: \"custom.approvals.v1.ApprovalService\","));
    assert!(explicit.contains("GetApprovalStatus: nexus.NewOperationReference"));
    assert!(explicit.contains(r#"]("get-approval-status"),"#));
    let default = read("approval_nexus.pb.go");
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
    let dir = output.path().join("bindings");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    let multi = fs::read_to_string(dir.join("multiple_services_nexus.pb.go")).unwrap();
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
    let single = fs::read_to_string(dir.join("approval_nexus.pb.go")).unwrap();
    assert!(single.contains("var ApprovalService"));
    assert!(!single.contains("var QueueService"));
}

#[test]
#[ignore = "requires protoc on PATH"]
fn collisions_fail_without_writing_partial_bindings() {
    let output = tempfile::tempdir().unwrap();
    // The annotation fixture and sample both declare a Go ApprovalService.
    let result = generate(
        output.path(),
        &["service_name.proto", "approvals/v1/approval.proto"],
    );
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("Go identifier ApprovalService")
            && error.contains("nexus.v1.ApprovalService")
            && error.contains("approvals.v1.ApprovalService"),
        "{error}"
    );
    assert!(!output.path().join("bindings").exists());

    let fixture = r#"syntax="proto3"; package other; import "google/protobuf/empty.proto";
      service Other { rpc Run(google.protobuf.Empty) returns (google.protobuf.Empty); }"#;
    fs::write(output.path().join("approval.proto"), fixture).unwrap();
    let result = generate(
        output.path(),
        &["approval.proto", "approvals/v1/approval.proto"],
    );
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("bindings/approval_nexus.pb.go is shared by approval.proto and approvals/v1/approval.proto"), "{error}");
    assert!(!output.path().join("bindings").exists());
}
