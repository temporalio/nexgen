//! Runs a Rust breaking-change rule for Buf.
//!
//! Uses binary PluginRPC to advertise the rule, receive the current and baseline
//! protobuf file descriptors, and return diagnostics to Buf.

use std::borrow::Cow;
use std::error::Error;
use std::io::{self, Read, Write};

use prost::{Message, Name};
use prost_reflect::{DescriptorPool, DynamicMessage, FileDescriptor, Value};
use prost_types::Any;

use crate::protocol::buf::plugin::check::v1::{
    CheckRequest, CheckResponse, ListCategoriesRequest, ListCategoriesResponse, ListRulesRequest,
    ListRulesResponse, Rule, RuleType,
};
use crate::protocol::pluginrpc::v1::{Code, Error as RpcError, Procedure, Request, Response, Spec};

pub(super) use crate::protocol::buf::plugin::check::v1::Annotation;
pub(super) use crate::protocol::buf::plugin::descriptor::v1::FileLocation;

const CHECK_PATH: &str = "/buf.plugin.check.v1.CheckService/Check";
const LIST_RULES_PATH: &str = "/buf.plugin.check.v1.CheckService/ListRules";
const LIST_CATEGORIES_PATH: &str = "/buf.plugin.check.v1.CheckService/ListCategories";
const CHECK_SCHEMA: &[u8] = include_bytes!("generated/buf-check.binpb");

type CheckHandler = fn(current: &[FileDescriptor], baseline: &[FileDescriptor]) -> Vec<Annotation>;

enum Command {
    Protocol,
    Spec,
    Check,
    ListRules,
    ListCategories,
}

pub(super) struct RuleSpec {
    id: &'static str,
    purpose: &'static str,
}

impl RuleSpec {
    pub(super) fn breaking(id: &'static str, purpose: &'static str) -> Self {
        Self { id, purpose }
    }
}

pub(super) fn run(rule: RuleSpec, check: CheckHandler) -> Result<(), Box<dyn Error>> {
    let output = match parse_args(std::env::args().skip(1))? {
        Command::Protocol => b"1\n".to_vec(),
        Command::Spec => Spec {
            procedures: [
                (CHECK_PATH, "check"),
                (LIST_RULES_PATH, "list-rules"),
                (LIST_CATEGORIES_PATH, "list-categories"),
            ]
            .into_iter()
            .map(|(path, argument)| Procedure {
                path: path.to_owned(),
                args: vec![argument.to_owned()],
            })
            .collect(),
        }
        .encode_to_vec(),
        Command::Check => rpc(|bytes| handle_check(bytes, &rule, check).map(pack))?,
        Command::ListRules => rpc(|bytes| {
            decode::<ListRulesRequest>(bytes)?;
            Ok(pack(ListRulesResponse {
                rules: vec![Rule {
                    id: rule.id.to_owned(),
                    purpose: rule.purpose.to_owned(),
                    r#type: RuleType::Breaking as i32,
                    ..Default::default()
                }],
                ..Default::default()
            }))
        })?,
        Command::ListCategories => rpc(|bytes| {
            decode::<ListCategoriesRequest>(bytes)?;
            Ok(pack(ListCategoriesResponse::default()))
        })?,
    };
    io::stdout().lock().write_all(&output)?;
    Ok(())
}

fn rpc(handle_request: impl FnOnce(&[u8]) -> Result<Any, RpcError>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    io::stdin().lock().read_to_end(&mut bytes)?;
    let response = match handle_request(&bytes) {
        Ok(value) => Response {
            value: Some(value),
            error: None,
        },
        Err(error) => Response {
            value: None,
            error: Some(error),
        },
    };
    Ok(response.encode_to_vec())
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Command, Box<dyn Error>> {
    let mut invocation = None;
    while let Some(arg) = args.next() {
        let format = if arg == "--format" {
            Some(args.next().ok_or("missing value for --format")?)
        } else {
            arg.strip_prefix("--format=").map(str::to_owned)
        };
        if let Some(format) = format {
            if format != "binary" {
                return Err(
                    format!("unsupported PluginRPC format {format:?}; expected binary").into(),
                );
            }
        } else if invocation.replace(arg).is_some() {
            return Err("expected one Buf PluginRPC command".into());
        }
    }

    match invocation.as_deref() {
        Some("--protocol") => Ok(Command::Protocol),
        Some("--spec") => Ok(Command::Spec),
        Some("check" | "/Check" | CHECK_PATH) => Ok(Command::Check),
        Some("list-rules" | "/ListRules" | LIST_RULES_PATH) => Ok(Command::ListRules),
        Some("list-categories" | "/ListCategories" | LIST_CATEGORIES_PATH) => {
            Ok(Command::ListCategories)
        }
        Some(other) => Err(format!("unknown Buf PluginRPC command: {other}").into()),
        None => Err("expected a Buf PluginRPC command".into()),
    }
}

fn request_value<M: Name>(bytes: &[u8]) -> Result<Option<Any>, RpcError> {
    let request = Request::decode(bytes).map_err(invalid_argument)?;
    if let Some(value) = &request.value
        && value.type_url.rsplit_once('/').map(|(_, name)| name) != Some(M::full_name().as_str())
    {
        return Err(invalid_argument(format!(
            "expected {}, got {}",
            M::full_name(),
            value.type_url
        )));
    }
    Ok(request.value)
}

fn decode<M: Name + Default>(bytes: &[u8]) -> Result<M, RpcError> {
    match request_value::<M>(bytes)? {
        Some(value) => M::decode(value.value.as_slice()).map_err(invalid_argument),
        None => Ok(M::default()),
    }
}

fn pack<M: Name>(message: M) -> Any {
    Any {
        type_url: format!("type.googleapis.com/{}", M::full_name()),
        value: message.encode_to_vec(),
    }
}

fn handle_check(
    bytes: &[u8],
    rule: &RuleSpec,
    check: CheckHandler,
) -> Result<CheckResponse, RpcError> {
    let Some(value) = request_value::<CheckRequest>(bytes)? else {
        return Ok(CheckResponse::default());
    };
    let pool =
        DescriptorPool::decode(CHECK_SCHEMA).map_err(|error| rpc_error(Code::Internal, error))?;
    let descriptor = pool
        .get_message_by_name(&CheckRequest::full_name())
        .ok_or_else(|| rpc_error(Code::Internal, "missing CheckRequest in embedded schema"))?;
    // CheckRequest::decode uses Prost's generated ServiceOptions and
    // MethodOptions, which skip unknown fields such as Nexus name overrides.
    // DynamicMessage keeps those bytes so the descriptor pool can resolve them.
    let request =
        DynamicMessage::decode(descriptor, value.value.as_slice()).map_err(invalid_argument)?;
    let rule_ids = list_field(&request, "rule_ids")?;
    if let Some(other) = rule_ids
        .iter()
        .filter_map(Value::as_str)
        .find(|&id| id != rule.id)
    {
        return Err(invalid_argument(format!("unknown rule ID {other:?}")));
    }
    if rule_ids.is_empty() {
        return Ok(CheckResponse::default());
    }

    let current = snapshot(&request, "file_descriptors")?;
    let baseline = snapshot(&request, "against_file_descriptors")?;
    Ok(CheckResponse {
        annotations: check(&current, &baseline),
    })
}

// The file field of google.protobuf.FileDescriptorSet, with descriptors left raw.
#[derive(Message)]
struct RawDescriptorSet {
    #[prost(bytes, repeated, tag = "1")]
    files: Vec<Vec<u8>>,
}

/// Reads the current or baseline descriptor list from a Buf check request.
///
/// Includes imports in the descriptor pool so protobuf types and custom options
/// resolve. Returns only the descriptors for files Buf selected for the check.
fn snapshot(request: &DynamicMessage, field: &str) -> Result<Vec<FileDescriptor>, RpcError> {
    let wrappers = list_field(request, field)?;
    let mut files = Vec::new();
    let mut checked_paths = Vec::new();
    for wrapper in wrappers.iter() {
        let wrapper = wrapper
            .as_message()
            .ok_or_else(|| invalid_argument("expected a file descriptor"))?;
        if !wrapper.has_field_by_name("file_descriptor_proto") {
            return Err(invalid_argument("missing file_descriptor_proto"));
        }
        let value = wrapper
            .get_field_by_name("file_descriptor_proto")
            .expect("known descriptor field");
        let file = value
            .as_message()
            .ok_or_else(|| invalid_argument("expected file_descriptor_proto message"))?;
        if !wrapper
            .get_field_by_name("is_import")
            .and_then(|v| v.as_bool())
            .unwrap_or_default()
        {
            let name = file
                .get_field_by_name("name")
                .and_then(|v| v.as_str().map(str::to_owned))
                .filter(|name| !name.is_empty())
                .ok_or_else(|| invalid_argument("protobuf descriptor has no filename"))?;
            checked_paths.push(name);
        }
        files.push(file.encode_to_vec());
    }

    let pool = DescriptorPool::decode(RawDescriptorSet { files }.encode_to_vec().as_slice())
        .map_err(invalid_argument)?;
    checked_paths
        .into_iter()
        .map(|name| {
            pool.get_file_by_name(&name)
                .ok_or_else(|| invalid_argument(format!("missing descriptor for {name}")))
        })
        .collect()
}

fn list_field<'a>(message: &'a DynamicMessage, field: &str) -> Result<Cow<'a, [Value]>, RpcError> {
    match message.get_field_by_name(field) {
        Some(Cow::Borrowed(Value::List(values))) => Ok(Cow::Borrowed(values)),
        Some(Cow::Owned(Value::List(values))) => Ok(Cow::Owned(values)),
        _ => Err(rpc_error(
            Code::Internal,
            format!("expected repeated field {field} in embedded schema"),
        )),
    }
}

fn invalid_argument(error: impl ToString) -> RpcError {
    rpc_error(Code::InvalidArgument, error)
}

fn rpc_error(code: Code, error: impl ToString) -> RpcError {
    RpcError {
        code: code as i32,
        message: error.to_string(),
    }
}
