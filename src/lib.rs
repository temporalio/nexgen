mod planning;

pub mod add_rpc;
pub mod descriptors;
pub mod error;
pub mod generator;
pub mod json_schema;
pub mod language;
pub mod nexgen_config;
pub mod parser;
pub mod spec;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use descriptors::DescriptorIndex;
use error::Result;
use generator::{GenerateFilesOptions, GeneratedFiles, GeneratedOutputLayout};
use language::Language;
use spec::{ApiSpecTree, CompilerPass};

pub use add_rpc::{
    AddMessageRequest, AddRpcRequest, add_message_to_file, add_message_to_string,
    add_messages_to_string, add_rpc_to_file, add_rpc_to_string,
};

pub struct GenerateRequest {
    pub config: nexgen_config::NexgenConfig,
    pub language: Language,
    pub input_paths: Vec<PathBuf>,
    /// Import path or namespace of a user-owned support package. Required for
    /// WIT generation in Go, Java, Python, TypeScript and .NET
    /// or ordinary JSON Schema generation.
    pub support_package: Option<String>,
    pub descriptor_paths: Vec<PathBuf>,
    pub output_path: PathBuf,
    pub format: bool,
    /// Java-only: the base package for generated types. Its last
    /// dot-separated segment must match the output directory's name. Ignored
    /// for other languages.
    pub java_package_name: Option<String>,
    /// TypeScript-only: the in-memory representation for materialized temporal
    /// `format` fields. `Default` is `TsDateTimeTypes::String`.
    pub ts_date_time_types: generator::TsDateTimeTypes,
    /// C#-only: the root namespace for generated types. Each input module's
    /// types live in a namespace below it. Ignored for other languages.
    pub dotnet_namespace: Option<String>,
}

/// Generate Go service definitions without a source-derived file name.
pub fn generate_go_definitions(
    spec: spec::ApiSpec,
    descriptors: &DescriptorIndex,
    package_name: &str,
) -> Result<GeneratedFiles> {
    generate_proto_definitions(
        Language::Go,
        spec,
        descriptors,
        PathBuf::new(),
        package_name,
    )
}

/// Compile external message types and service definitions from a protoc request.
pub fn generate_proto_definitions(
    language: Language,
    spec: spec::ApiSpec,
    descriptors: &DescriptorIndex,
    source_path: PathBuf,
    package_name: &str,
) -> Result<GeneratedFiles> {
    let tree = ApiSpecTree::single_from_path(spec, source_path);
    generator::generate_files_for_tree_with_mode_and_options(
        language,
        tree,
        descriptors,
        GenerationMode::DefinitionsOnly,
        GenerateFilesOptions {
            go_output_dir_name: package_name.to_owned(),
            go_proto_operation_references: language == Language::Go,
            ..Default::default()
        },
    )
}

pub fn generate_to_file(request: &GenerateRequest) -> Result<()> {
    let _config_scope = nexgen_config::scope(request.config.clone());
    // A resolved output path with no name at all (the filesystem root, or
    // `..` past it) is never a real output directory: Go and Java derive
    // package names from its basename, and for every language it means the
    // caller pointed `--output` somewhere unintended.
    if absolute_output_path(&request.output_path)?
        .file_name()
        .is_none()
    {
        return Err(error::Error::OutputPathIsRoot {
            path: request.output_path.clone(),
        });
    }

    let wit_input = parser::is_wit_input(&request.input_paths)?;
    if wit_input
        && matches!(
            request.language,
            Language::Dotnet
                | Language::Go
                | Language::Java
                | Language::Python
                | Language::TypeScript
        )
        && request.support_package.as_deref().is_none_or(str::is_empty)
    {
        return Err(error::Error::MissingSupportPackage {
            language: request.language,
        });
    }

    // WIT input names its own C# namespace; JSON Schema input has none, and a
    // guessed default would move every type whenever the input set changed.
    if !wit_input
        && request.language == Language::Dotnet
        && request
            .dotnet_namespace
            .as_deref()
            .is_none_or(str::is_empty)
    {
        return Err(error::Error::InvalidOutputNamespace {
            language: Language::Dotnet,
            reason: "JSON Schema generation requires `--namespace`, the root namespace for the generated types (for example `--namespace Acme.Payments.Contracts`)".to_string(),
        });
    }

    let tree = parser::load_api_spec_tree_for_language_with_inputs(
        request.language,
        &request.input_paths,
    )?;
    let descriptors = DescriptorIndex::load_many(&request.descriptor_paths)?;
    let options = GenerateFilesOptions {
        go_proto_operation_references: false,
        go_output_dir_name: if request.language == Language::Go {
            output_dir_name(&request.output_path)?
        } else {
            String::new()
        },
        java_package_root: if request.language == Language::Java {
            Some(resolve_java_package(request)?)
        } else {
            None
        },
        ts_date_time_types: request.ts_date_time_types,
        support_package: request.support_package.clone(),
        dotnet_namespace: if request.language == Language::Dotnet {
            request.dotnet_namespace.clone()
        } else {
            None
        },
    };
    let generated = compile_tree_to_files(request.language, tree, &descriptors, options)?;
    print_warnings(&generated);

    write_generated_files(&request.output_path, &generated)?;

    if request.format {
        format_generated_files(request.language, &request.output_path)?;
    }

    Ok(())
}

/// The compiler's explicit high-level pipeline. Parsing is deliberately kept
/// at the call site: different input frontends produce the authored tree, then
/// every common compiler pass is visible here in order.
pub(crate) fn compile_tree_to_files(
    language: Language,
    authored_tree: ApiSpecTree,
    descriptors: &DescriptorIndex,
    options: GenerateFilesOptions,
) -> Result<GeneratedFiles> {
    generator::validate_targets(language)?;
    // parse (frontend) -> validate authored intent -> select target metadata
    let authored_tree =
        planning::AuthoredValidationPass::new(descriptors, language).apply(authored_tree)?;
    let selected_tree = planning::LanguageSelectionPass::new(language)
        .apply(authored_tree)
        .expect("language selection is infallible");
    let selected_tree = planning::SelectedValidationPass.apply(selected_tree)?;

    // selected IR -> resource bindings -> operation relationships -> lowered
    // operation results -> planned types -> reachability-pruned planned IR ->
    // checked client polls
    let resource_bound_tree =
        planning::ResourceResolutionPass::new(descriptors, nexgen_config::current().targets)
            .apply(selected_tree)?;
    let operation_bound_tree = planning::OperationBindingPass::new().apply(resource_bound_tree)?;
    let operation_lowered_tree =
        planning::OperationLoweringPass::new().apply(operation_bound_tree)?;
    let type_planning = planning::TypePlanningPass::new(&operation_lowered_tree, descriptors);
    let planned_tree = type_planning.apply(operation_lowered_tree)?;
    let planned_tree = planning::ReachabilityPass::new().apply(planned_tree)?;
    let planned_tree = planning::PollValidationPass.apply(planned_tree)?;

    // planned IR -> emitted JSON names -> render target-language files
    let name_resolution = planning::EmittedNameResolutionPass::new(language, &planned_tree)?;
    let generator_ready_tree = name_resolution.apply(planned_tree)?;
    generator::generate_files_from_planned_tree(
        language,
        &generator_ready_tree,
        descriptors,
        options,
    )
}

/// The output directory's basename, used as the Go package name — matching
/// the Go convention that a package's name is its directory's name. Resolved
/// against the working directory so relative paths, including `.` and `..`,
/// name the real directory rather than being read as a literal path segment
/// (`Path::file_name` returns `None` for a path that lexically terminates in
/// `.` or `..`).
///
/// `generate_to_file` already rejects an output path that resolves to the
/// filesystem root before this runs, so `OutputPathIsRoot` here is
/// unreachable through that caller; the check exists so this function is
/// correct standing alone. A non-UTF-8 path component is a real, if rare,
/// case: reported as an error rather than guessed at.
fn output_dir_name(output_path: &Path) -> Result<String> {
    let resolved = absolute_output_path(output_path)?;
    let name = resolved
        .file_name()
        .ok_or_else(|| error::Error::OutputPathIsRoot {
            path: output_path.to_path_buf(),
        })?;
    name.to_str()
        .map(str::to_string)
        .ok_or_else(|| error::Error::OutputPathNotUtf8 {
            path: output_path.to_path_buf(),
        })
}

/// Resolves `output_path` to an absolute, lexically normalized path: relative
/// paths are joined onto the working directory, then `.`/`..` components are
/// collapsed without touching the filesystem (the output directory may not
/// exist yet, so this can't just `fs::canonicalize`).
fn absolute_output_path(output_path: &Path) -> Result<PathBuf> {
    let absolute = if output_path.is_absolute() {
        output_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| error::Error::ReadFile {
                path: PathBuf::from("."),
                source,
            })?
            .join(output_path)
    };
    Ok(normalize_path(&absolute))
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
                if matches!(normalized.last(), Some(std::path::Component::Normal(_))) =>
            {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }
    normalized.into_iter().collect()
}

/// Resolves the Java base package from the request's `--package-name`,
/// enforcing that its last dot-separated segment matches the output
/// directory's name — the Java convention that a package's leaf segment is
/// its directory. `--package-name` is required for Java.
fn resolve_java_package(request: &GenerateRequest) -> Result<String> {
    let package_name = request.java_package_name.as_deref().ok_or_else(|| {
        error::Error::InvalidOutputNamespace {
            language: Language::Java,
            reason: "code generation requires `--package-name`".to_string(),
        }
    })?;
    let output_dir_name = output_dir_name(&request.output_path)?;
    let last_segment = package_name.rsplit('.').next().unwrap_or(package_name);
    if last_segment != output_dir_name {
        return Err(error::Error::InvalidOutputNamespace {
            language: Language::Java,
            reason: format!(
                "`--package-name {package_name}` must end with the output directory name `{output_dir_name}`, but its last segment is `{last_segment}`; point `--output` at a directory named `{last_segment}` or change the package's last segment to `{output_dir_name}`"
            ),
        });
    }
    Ok(package_name.to_string())
}

/// Format files at `output_path` using the target language's formatter from `PATH`.
///
/// Supports Go, Java, Python, and TypeScript. Directory output may include
/// handwritten files; formatting is not restricted to files emitted by Nexgen.
/// The caller is responsible for making the formatter available.
pub fn format_generated_files(language: Language, output_path: &Path) -> Result<()> {
    if let Some(mut command) = formatter_command(language, output_path)? {
        run_formatter(&mut command, output_path)?;
    }
    Ok(())
}

fn run_formatter(command: &mut Command, output_path: &Path) -> Result<()> {
    let description = format!("{command:?}");
    let status = command
        .status()
        .map_err(|source| error::Error::RunFormatter {
            path: output_path.to_path_buf(),
            command: description.clone(),
            source,
        })?;

    if !status.success() {
        return Err(error::Error::FormatterFailed {
            path: output_path.to_path_buf(),
            command: description,
            status,
        });
    }

    Ok(())
}

fn print_warnings(generated: &GeneratedFiles) {
    for warning in &generated.warnings {
        eprintln!("warning: {warning}");
    }
}

/// Writes the generated files into `output_path`, creating directories as
/// needed. Nothing already on disk is deleted: an existing output directory is
/// written into rather than replaced, so hand-written files living alongside
/// generated ones survive. Generated files themselves are overwritten in
/// place, which also means a file left over from a previous run whose source
/// definition has since been renamed or removed stays until it is deleted.
fn write_generated_files(output_path: &Path, generated: &GeneratedFiles) -> Result<()> {
    match generated.layout {
        GeneratedOutputLayout::SingleFile => {
            if let Some(parent) = output_path.parent() {
                fs::create_dir_all(parent).map_err(|source| error::Error::WriteFile {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
            fs::write(
                output_path,
                generated
                    .single_file_contents()
                    .expect("single-file output should contain one file"),
            )
            .map_err(|source| error::Error::WriteFile {
                path: output_path.to_path_buf(),
                source,
            })?;
        }
        GeneratedOutputLayout::Directory => {
            if output_path.is_file() {
                return Err(error::Error::OutputPathExists {
                    path: output_path.to_path_buf(),
                });
            }
            fs::create_dir_all(output_path).map_err(|source| error::Error::WriteFile {
                path: output_path.to_path_buf(),
                source,
            })?;

            for (relative_path, contents) in &generated.files {
                let path = output_path.join(relative_path);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|source| error::Error::WriteFile {
                        path: parent.to_path_buf(),
                        source,
                    })?;
                }
                fs::write(&path, contents).map_err(|source| error::Error::WriteFile {
                    path: path.clone(),
                    source,
                })?;
            }
        }
    }

    Ok(())
}

fn formatter_command(language: Language, output_path: &Path) -> Result<Option<Command>> {
    match language {
        Language::Java => generator::java::format::command(output_path),
        Language::Go => {
            let mut command = Command::new("gofmt");
            command.arg("-w").arg(output_path);
            Ok(Some(command))
        }
        Language::Python => {
            let mut command = Command::new("ruff");
            command
                .args(["format", "--line-length", "88"])
                .arg(output_path);
            Ok(Some(command))
        }
        // Let the generated package choose its own oxfmt configuration.
        Language::TypeScript => {
            let mut command = Command::new("oxfmt");
            // oxfmt rejects paths containing `..`.
            command
                .arg("--write")
                .arg(absolute_output_path(output_path)?);
            Ok(Some(command))
        }
        _ => Err(error::Error::UnsupportedLanguage { language }),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::path::PathBuf;

    use super::{
        GenerateRequest, formatter_command, generate_to_file, output_dir_name, resolve_java_package,
    };
    use crate::language::Language;

    fn java_request(output_path: &str, java_package_name: Option<&str>) -> GenerateRequest {
        GenerateRequest {
            config: Default::default(),
            language: Language::Java,
            input_paths: Vec::new(),
            support_package: None,
            descriptor_paths: Vec::new(),
            output_path: PathBuf::from(output_path),
            format: false,
            java_package_name: java_package_name.map(str::to_string),
            ts_date_time_types: Default::default(),
            dotnet_namespace: None,
        }
    }

    #[test]
    fn wit_requires_support_package_before_reading_input() {
        for language in [
            Language::Dotnet,
            Language::Go,
            Language::Java,
            Language::Python,
            Language::TypeScript,
        ] {
            let mut request = java_request("/tmp/example", None);
            request.language = language;
            request.input_paths = vec![PathBuf::from("missing.wit")];
            assert!(matches!(
                generate_to_file(&request).unwrap_err(),
                crate::error::Error::MissingSupportPackage { language: missing } if missing == language
            ));
        }
    }

    #[test]
    fn json_schema_csharp_requires_a_namespace() {
        let input =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("samples/schemas/chat.nexusrpc.yaml");
        for namespace in [None, Some(String::new())] {
            let mut request = java_request("/tmp/example", None);
            request.language = Language::Dotnet;
            request.input_paths = vec![input.clone()];
            request.dotnet_namespace = namespace;
            assert!(matches!(
                generate_to_file(&request).unwrap_err(),
                crate::error::Error::InvalidOutputNamespace {
                    language: Language::Dotnet,
                    reason,
                } if reason.contains("requires `--namespace`")
                    && reason.contains("--namespace Acme.Payments.Contracts")
            ));
        }
    }

    #[test]
    fn json_schema_does_not_require_a_support_package() {
        let temp = tempfile::tempdir().unwrap();
        let input =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("samples/schemas/chat.nexusrpc.yaml");
        for language in [
            Language::Dotnet,
            Language::Go,
            Language::Java,
            Language::Python,
            Language::TypeScript,
        ] {
            let mut request = java_request("/tmp/example", None);
            request.language = language;
            request.input_paths = vec![input.clone()];
            request.output_path = temp.path().join(language.as_str());
            if language == Language::Java {
                request.java_package_name = Some("java".into());
            }
            request.dotnet_namespace = Some("Example.Chat".to_string());
            generate_to_file(&request).unwrap();
            assert!(request.output_path.exists());
        }
    }

    #[test]
    fn chooses_python_formatter_command() {
        let command = formatter_command(Language::Python, Path::new("output"))
            .unwrap()
            .unwrap();
        assert_eq!(command.get_program(), "ruff");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["format", "--line-length", "88", "output"]
        );
    }

    #[test]
    fn chooses_typescript_formatter_command() {
        let command = formatter_command(Language::TypeScript, Path::new("nested/../output"))
            .unwrap()
            .unwrap();
        assert_eq!(command.get_program(), "oxfmt");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                std::ffi::OsStr::new("--write"),
                std::env::current_dir().unwrap().join("output").as_os_str(),
            ]
        );
    }

    #[test]
    fn chooses_go_formatter_command() {
        let command = formatter_command(Language::Go, Path::new("output with spaces"))
            .unwrap()
            .unwrap();
        assert_eq!(command.get_program(), "gofmt");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["-w", "output with spaces"]
        );
    }

    #[test]
    fn java_without_java_files_needs_no_formatter() {
        let output = tempfile::tempdir().unwrap();
        assert!(
            formatter_command(Language::Java, output.path())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn output_dir_name_resolves_plain_absolute_path() {
        assert_eq!(output_dir_name(Path::new("/tmp/foo/bar")).unwrap(), "bar");
    }

    #[test]
    fn output_dir_name_collapses_trailing_current_dir() {
        // `Path::file_name` alone returns `None` for a path that lexically
        // terminates in `.`; normalization must resolve it to the real
        // directory name instead.
        assert_eq!(output_dir_name(Path::new("/tmp/foo/bar/.")).unwrap(), "bar");
    }

    #[test]
    fn output_dir_name_collapses_trailing_parent_dir() {
        // Same for a path that lexically terminates in `..`: it must resolve
        // to the parent directory's real name, not `None`.
        assert_eq!(
            output_dir_name(Path::new("/tmp/foo/bar/..")).unwrap(),
            "foo"
        );
    }

    #[test]
    fn output_dir_name_collapses_internal_parent_dir() {
        assert_eq!(
            output_dir_name(Path::new("/tmp/foo/../bar")).unwrap(),
            "bar"
        );
    }

    #[test]
    fn output_dir_name_rejects_filesystem_root() {
        // `generate_to_file` also rejects a root output path up front, but
        // this function must be correct standing alone rather than relying
        // on that caller.
        assert!(matches!(
            output_dir_name(Path::new("/")).unwrap_err(),
            crate::error::Error::OutputPathIsRoot { path } if path == Path::new("/")
        ));
    }

    #[test]
    fn resolve_java_package_accepts_matching_last_segment() {
        let request = java_request("/tmp/foo/chat", Some("json_schema.definitions.chat"));
        assert_eq!(
            resolve_java_package(&request).unwrap(),
            "json_schema.definitions.chat"
        );
    }

    #[test]
    fn resolve_java_package_accepts_single_segment_matching_directory() {
        let request = java_request("/tmp/foo/chat", Some("chat"));
        assert_eq!(resolve_java_package(&request).unwrap(), "chat");
    }

    #[test]
    fn resolve_java_package_rejects_mismatched_last_segment() {
        let request = java_request("/tmp/foo/chat", Some("com.example.wrong"));
        assert!(matches!(
            resolve_java_package(&request).unwrap_err(),
            crate::error::Error::InvalidOutputNamespace {
                language: Language::Java,
                reason,
            } if reason.contains("`--package-name com.example.wrong`")
                && reason.contains("output directory name `chat`")
                && reason.contains("last segment is `wrong`")
                && reason.contains("point `--output` at a directory named `wrong`")
        ));
    }

    #[test]
    fn resolve_java_package_requires_package_name() {
        let request = java_request("/tmp/foo/chat", None);
        assert!(matches!(
            resolve_java_package(&request).unwrap_err(),
            crate::error::Error::InvalidOutputNamespace {
                language: Language::Java,
                reason,
            } if reason.contains("requires `--package-name`")
        ));
    }
}
