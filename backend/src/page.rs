//! Paged responses.

use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Page<T> {
    /// Total number of matching records.
    pub(crate) total: u64,
    pub(crate) items: Vec<T>,
}

pub(crate) fn default_per_page() -> u32 {
    50
}
