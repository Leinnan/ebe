// bench:api

/// Where and why a program was rejected or stopped.
pub struct Error {
    pub stage: &'static str,
    pub line: i32,
    pub message: String,
}

impl Error {
    pub fn new(stage: &'static str, line: i32, message: String) -> Error {
        Error { stage: stage, line: line, message: message }
    }

    pub fn describe(&self) -> String {
        format!("{} error on line {}: {}", self.stage, self.line, self.message.as_str())
    }
}
