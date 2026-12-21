use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const PLUGIN: &str = env!("CARGO_BIN_EXE_protoc-gen-nexgen");
const OPTIONS: [&str; 7] = [
    "include-service-tags=pilot",
    "lang=go",
    "include-service-tags=partner",
    "exclude-service-tags=internal",
    "include-operation-tags=read",
    "include-operation-tags=audit",
    "exclude-operation-tags=internal",
];

#[test]
#[ignore = "requires buf, go, and protoc on PATH"]
fn generates_and_compiles_tagged_go_bindings() {
    let root = tempfile::tempdir().unwrap();
    let protos = root.path().join("proto");
    let messages = protos.join("messages/v1");
    let annotations = protos.join("nexusannotations/v1");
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
    fs::write(
        protos.join("tagged_services.proto"),
        include_str!("fixtures/protobuf/tagged_services.proto"),
    )
    .unwrap();
    // This untagged service would collide with ApprovalService's Go output.
    fs::write(
        protos.join("conflicting_service.proto"),
        include_str!("fixtures/protobuf/conflicting_service.proto"),
    )
    .unwrap();

    let protoc_output = root.path().join("from-protoc");
    fs::create_dir(&protoc_output).unwrap();
    assert_success(
        Command::new("protoc")
            .arg("-I")
            .arg(&protos)
            .arg(format!("--plugin=protoc-gen-nexgen={PLUGIN}"))
            .arg(format!("--nexgen_out={}", protoc_output.display()))
            .args(OPTIONS.map(|option| format!("--nexgen_opt={option}")))
            .args(["tagged_services.proto", "conflicting_service.proto"])
            .output()
            .unwrap(),
    );

    let template = root.path().join("buf.gen.yaml");
    let plugin = serde_json::to_string(PLUGIN).unwrap();
    let options = serde_json::to_string(&OPTIONS).unwrap();
    fs::write(
        &template,
        format!(
            "version: v2\nplugins:\n  - local: {plugin}\n    out: from-buf\n    opt: {options}\n",
        ),
    )
    .unwrap();
    assert_success(
        Command::new("buf")
            .args(["generate", "proto", "--template"])
            .arg(template)
            .current_dir(root.path())
            .output()
            .unwrap(),
    );

    compile_bindings(&protoc_output);
    compile_bindings(&root.path().join("from-buf"));

    let empty = root.path().join("empty");
    fs::create_dir(&empty).unwrap();
    assert_success(
        Command::new("protoc")
            .arg("-I")
            .arg(&protos)
            .arg(format!("--plugin=protoc-gen-nexgen={PLUGIN}"))
            .arg(format!("--nexgen_out={}", empty.display()))
            .args([
                "--nexgen_opt=lang=go",
                "--nexgen_opt=include-service-tags=no-match",
                "tagged_services.proto",
            ])
            .output()
            .unwrap(),
    );
    assert!(fs::read_dir(empty).unwrap().next().is_none());
}

fn compile_bindings(output: &Path) {
    let messages = output.join("protobuf/messages/v1");
    fs::create_dir_all(&messages).unwrap();
    fs::write(output.join("go.mod"), include_str!("../samples/go/go.mod")).unwrap();
    fs::write(output.join("go.sum"), include_str!("../samples/go/go.sum")).unwrap();
    fs::write(
        messages.join("approval_messages.pb.go"),
        include_str!("../samples/go/protobuf/messages/v1/approval_messages.pb.go"),
    )
    .unwrap();
    fs::write(
        output.join("nexus/tagged_bindings_test.go"),
        include_str!("fixtures/protobuf/tagged_bindings_test.go"),
    )
    .unwrap();
    assert_success(
        Command::new("go")
            .args(["test", "-mod=readonly", "./nexus"])
            .env("GOWORK", "off")
            .current_dir(output)
            .output()
            .unwrap(),
    );
}

fn assert_success(output: Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
