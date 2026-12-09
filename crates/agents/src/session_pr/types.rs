/// How far a session's transcript was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub transcript_path: String,
    pub offset: u64,
}
