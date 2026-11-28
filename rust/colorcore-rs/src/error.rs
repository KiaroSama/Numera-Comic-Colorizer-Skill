#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("Invalid color data: {0}")]
    Invalid(&'static str),
    #[error("Compute failed: {0}")]
    Backend(String),
    #[error("GPU device lost: {0}")]
    DeviceLost(String),
}
pub type CoreResult<T> = Result<T, CoreError>;
