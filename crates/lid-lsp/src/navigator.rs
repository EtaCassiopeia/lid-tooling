//! The Intent Navigator's protocol, for any client that draws the project
//! graph.
//!
//! * `lid/graph` (request, params [`GraphParams`]): the project as
//!   [`lid_core::navigator::Graph`].
//! * `workspace/executeCommand` with one of [`COMMANDS`]: an edit of
//!   `index.yaml` or a spec file, keyed by ID. The single argument is an
//!   object of the command's args struct below; success returns
//!   `{ "message": … }`. A validation failure is `InvalidParams`, a failed
//!   write `InternalError`.
//! * `lid/graphChanged` (notification, params `{}`): the repo was reloaded;
//!   re-request `lid/graph`.
//!
//! The server advertises `capabilities.experimental.lidNavigator.version`
//! ([`PROTOCOL_VERSION`]). Additive fields keep the version; renames and
//! removals bump it.

use lid_core::LidError;
use lid_core::edit::{
    AddSegment, ConnectionKind, EditError, Edited, UpdateSegment, add_segment, add_spec,
    remove_connection, set_spec_status, update_segment,
};
use lid_core::lock::LockedRepo;
use lid_core::model::{SegmentId, SpecId, SpecStatus, Status};
use serde::Deserialize;
use tower_lsp::jsonrpc::Error;
use tower_lsp::lsp_types::Url;
use tower_lsp::lsp_types::notification::Notification;

/// The `lidNavigator` protocol version this server speaks.
pub const PROTOCOL_VERSION: u32 = 1;

pub const ADD_SEGMENT: &str = "lid.navigator.addSegment";
pub const UPDATE_SEGMENT: &str = "lid.navigator.updateSegment";
pub const REMOVE_CONNECTION: &str = "lid.navigator.removeConnection";
pub const ADD_SPEC: &str = "lid.navigator.addSpec";
pub const SET_SPEC_STATUS: &str = "lid.navigator.setSpecStatus";

/// Every command `workspace/executeCommand` accepts.
pub const COMMANDS: [&str; 5] = [
    ADD_SEGMENT,
    UPDATE_SEGMENT,
    REMOVE_CONNECTION,
    ADD_SPEC,
    SET_SPEC_STATUS,
];

/// The `lid/graphChanged` notification, sent with `{}` params.
#[derive(Debug)]
pub enum GraphChanged {}

impl Notification for GraphChanged {
    type Params = serde_json::Value;
    const METHOD: &'static str = "lid/graphChanged";
}

/// Params of `lid/graph`. Always an object, `{}` at minimum: tower-lsp
/// rejects a request without `params`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphParams {
    /// A file URI inside the project, used to find it when no repo is
    /// loaded yet.
    pub root: Option<Url>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddSegmentArgs {
    segment_id: String,
    status: String,
    detail: String,
    #[serde(default)]
    blocks: Vec<String>,
    #[serde(default)]
    children: Vec<String>,
    spec_prefix: Option<String>,
    parent: Option<String>,
}

/// An empty `next` or `drift` clears the field.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateSegmentArgs {
    segment_id: String,
    status: Option<String>,
    next: Option<String>,
    drift: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoveConnectionArgs {
    kind: ConnectionKind,
    segment_id: String,
    target: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddSpecArgs {
    segment_id: String,
    spec_id: String,
    text: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetSpecStatusArgs {
    spec_id: String,
    status: SpecStatus,
}

/// A command with its arguments parsed, ready to run.
#[derive(Debug)]
pub enum Command {
    AddSegment(AddSegment),
    UpdateSegment(UpdateSegment),
    RemoveConnection(ConnectionKind, SegmentId, SegmentId),
    AddSpec(SegmentId, SpecId, String),
    SetSpecStatus(SpecId, SpecStatus),
}

fn segment_id(value: &str) -> Result<SegmentId, EditError> {
    SegmentId::parse(value).map_err(|e| EditError::InvalidSegmentId(e.to_string()))
}

fn spec_id(value: &str) -> Result<SpecId, EditError> {
    SpecId::parse(value).map_err(|e| EditError::InvalidSpecId(e.to_string()))
}

fn status(value: &str) -> Result<Status, EditError> {
    Ok(value.parse::<Status>()?)
}

fn args<T: for<'de> Deserialize<'de>>(argument: serde_json::Value) -> Result<T, Error> {
    serde_json::from_value(argument)
        .map_err(|e| Error::invalid_params(format!("invalid command arguments: {e}")))
}

impl Command {
    /// Parse the command `name` with its single object `argument`.
    ///
    /// # Errors
    /// `InvalidParams` for an unknown command, arguments of the wrong
    /// shape, or an invalid ID or status.
    pub fn parse(name: &str, argument: serde_json::Value) -> Result<Self, Error> {
        let parsed = match name {
            ADD_SEGMENT => {
                let a: AddSegmentArgs = args(argument)?;
                (|| -> Result<Self, EditError> {
                    Ok(Self::AddSegment(AddSegment {
                        segment_id: segment_id(&a.segment_id)?,
                        status: status(&a.status)?,
                        detail: a.detail,
                        blocks: a
                            .blocks
                            .iter()
                            .map(|s| segment_id(s))
                            .collect::<Result<_, _>>()?,
                        children: a
                            .children
                            .iter()
                            .map(|s| segment_id(s))
                            .collect::<Result<_, _>>()?,
                        spec_prefix: a.spec_prefix,
                        parent: a.parent.as_deref().map(segment_id).transpose()?,
                    }))
                })()
            }
            UPDATE_SEGMENT => {
                let a: UpdateSegmentArgs = args(argument)?;
                (|| -> Result<Self, EditError> {
                    Ok(Self::UpdateSegment(UpdateSegment {
                        segment_id: segment_id(&a.segment_id)?,
                        status: a.status.as_deref().map(status).transpose()?,
                        next: a.next,
                        drift: a.drift,
                        blocks: None,
                        children: None,
                        parent: None,
                    }))
                })()
            }
            REMOVE_CONNECTION => {
                let a: RemoveConnectionArgs = args(argument)?;
                (|| -> Result<Self, EditError> {
                    Ok(Self::RemoveConnection(
                        a.kind,
                        segment_id(&a.segment_id)?,
                        segment_id(&a.target)?,
                    ))
                })()
            }
            ADD_SPEC => {
                let a: AddSpecArgs = args(argument)?;
                (|| -> Result<Self, EditError> {
                    Ok(Self::AddSpec(
                        segment_id(&a.segment_id)?,
                        spec_id(&a.spec_id)?,
                        a.text,
                    ))
                })()
            }
            SET_SPEC_STATUS => {
                let a: SetSpecStatusArgs = args(argument)?;
                spec_id(&a.spec_id).map(|id| Self::SetSpecStatus(id, a.status))
            }
            other => {
                return Err(Error::invalid_params(format!("unknown command: {other}")));
            }
        };
        parsed.map_err(|e| edit_error(&e))
    }

    /// Run the edit against `repo`. Blocking: call from `spawn_blocking`.
    ///
    /// # Errors
    /// The [`EditError`] of the operation.
    pub fn run(&self, repo: &LockedRepo) -> Result<Edited, EditError> {
        let without_warning = |action| Edited {
            action,
            warning: None,
        };
        match self {
            Self::AddSegment(input) => add_segment(repo, input),
            Self::UpdateSegment(input) => update_segment(repo, input),
            Self::RemoveConnection(kind, segment, target) => {
                remove_connection(repo, *kind, segment, target)
            }
            Self::AddSpec(segment, id, text) => {
                add_spec(repo, segment, id, text).map(without_warning)
            }
            Self::SetSpecStatus(id, status) => {
                set_spec_status(repo, id, *status).map(without_warning)
            }
        }
    }
}

/// Validation failures are `InvalidParams`. A failed write or a malformed
/// `index.yaml` is the project's fault, not the request's: `InternalError`.
#[must_use]
pub fn edit_error(e: &EditError) -> Error {
    match e {
        EditError::Io(_) | EditError::InvalidIndex(_) => {
            let mut err = Error::internal_error();
            err.message = e.to_string().into();
            err
        }
        _ => Error::invalid_params(e.to_string()),
    }
}

/// A JSON-RPC error carrying the load error's message.
#[must_use]
pub fn load_error(e: &LidError) -> Error {
    let mut err = Error::internal_error();
    err.message = e.to_string().into();
    err
}
