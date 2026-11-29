#[derive(Debug)]
pub enum CoreError {
    /// No such body.
    NotFound(u32),
    Invalid { reason: String },
}

pub type Result<T> = std::result::Result<T, CoreError>;
