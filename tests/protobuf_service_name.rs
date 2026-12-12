#![cfg(feature = "advanced")]

use std::{fs, process::Command};

#[test]
#[ignore = "requires protoc on PATH"]
fn service_and_operation_wire_names_respect_defaults_and_overrides() {
    let output = tempfile::tempdir().unwrap();
    let generate = |input: &str| {
        let result = Command::new("protoc")
            .args([
                "-I",
                "tests/fixtures/protobuf",
                "-I",
                "advanced/samples/go/protobuf/proto",
            ])
            .arg(concat!(
                "--plugin=protoc-gen-nexgen=",
                env!("CARGO_BIN_EXE_protoc-gen-nexgen")
            ))
            .arg(format!("--nexgen_out={}", output.path().display()))
            .args(["--nexgen_opt=lang=go", input])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    generate("service_name.proto");
    generate("approvals/v1/approval.proto");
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
