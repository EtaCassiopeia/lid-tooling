use lid_core::edit::EditError;
use lid_core::query::QueryError;
use rmcp::model::ErrorData;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum McpToolError {
    #[error("not a LID repository: {0}")]
    NotALidRepo(String),

    #[error(
        "schema_version {found} is not supported (supported: {supported:?}){}",
        lid_core::error::schema_migration_hint(*found)
    )]
    UnsupportedSchemaVersion {
        found: u32,
        supported: &'static [u32],
    },

    #[error("segment not found: {0}")]
    SegmentNotFound(String),

    #[error("spec not found: {0}")]
    SpecNotFound(String),

    #[error("segment already exists: {0}")]
    DuplicateSegment(String),

    #[error("spec already exists: {0}")]
    DuplicateSpec(String),

    #[error("invalid segment id: {0}")]
    InvalidSegmentId(String),

    #[error("invalid spec id: {0}")]
    InvalidSpecId(String),

    #[error("invalid status: {0}")]
    InvalidStatus(String),

    #[error("{0}")]
    InvalidInput(String),

    #[error("path is outside the project: {0}")]
    PathOutsideProject(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<EditError> for McpToolError {
    fn from(e: EditError) -> Self {
        match e {
            EditError::InvalidSegmentId(s) => Self::InvalidSegmentId(s),
            EditError::InvalidSpecId(s) => Self::InvalidSpecId(s),
            EditError::InvalidStatus(s) => Self::InvalidStatus(s),
            EditError::DuplicateSegment(s) => Self::DuplicateSegment(s),
            EditError::DuplicateSpec(s) => Self::DuplicateSpec(s),
            EditError::SegmentNotFound(s) => Self::SegmentNotFound(s),
            EditError::SpecNotFound(s) => Self::SpecNotFound(s),
            e @ EditError::PrefixMismatch { .. } => Self::InvalidSpecId(e.to_string()),
            e @ (EditError::InvalidDetail(_)
            | EditError::SectionNotFound(_)
            | EditError::InvalidSpecText(_)
            | EditError::InvalidIndex(_)
            | EditError::InvalidRelation(_)
            | EditError::ConnectionNotFound { .. }) => Self::InvalidInput(e.to_string()),
            EditError::Io(e) => Self::Io(e),
        }
    }
}

impl From<QueryError> for McpToolError {
    fn from(e: QueryError) -> Self {
        match e {
            QueryError::UnknownSegment(s) | QueryError::NoSpecsFile(s) => Self::SegmentNotFound(s),
            QueryError::UnknownSpec(s) => Self::SpecNotFound(s),
            e @ QueryError::NoPrefix(_) => Self::InvalidInput(e.to_string()),
        }
    }
}

impl From<McpToolError> for ErrorData {
    fn from(e: McpToolError) -> Self {
        ErrorData::invalid_params(e.to_string(), None)
    }
}
