/// A problem in a `.kome` file, with what to write instead when we know.
#[derive(Debug, Clone, PartialEq)]
pub struct Diag {
    /// Which file, once somebody who knows has said so.
    pub module: Option<usize>,
    pub line: u32,
    pub message: String,
    pub help: Option<String>,
}

pub type Res<T> = Result<T, Diag>;

pub fn fail<T>(line: u32, message: impl Into<String>) -> Res<T> {
    Err(Diag { module: None, line, message: message.into(), help: None })
}

pub fn fail_with<T>(line: u32, message: impl Into<String>, help: impl Into<String>) -> Res<T> {
    Err(Diag { module: None, line, message: message.into(), help: Some(help.into()) })
}

impl Diag {
    pub fn within(mut self, module: usize) -> Diag {
        self.module.get_or_insert(module);
        self
    }

    pub fn render(&self, path: &str, source: &str) -> String {
        let text = source.lines().nth(self.line.saturating_sub(1) as usize).unwrap_or("");
        let mut out = format!("error: {}\n  --> {path}:{}\n   | {text}", self.message, self.line);
        if let Some(help) = &self.help {
            out.push_str(&format!("\n   = help: {help}"));
        }
        out
    }
}
