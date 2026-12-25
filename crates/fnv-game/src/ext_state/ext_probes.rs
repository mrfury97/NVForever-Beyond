//! What `ext_probes` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

/// One query step of a job.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryStep {
    /// The whole function script (`Begin Function { } … End`).
    pub script: String,
    /// The row's id.
    pub label: String,
    /// The answer as text whatever its type (the capture's `text` steps).
    pub text: bool,
}
