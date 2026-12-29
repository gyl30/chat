use serde_json::Value;

pub type RpcResult = Result<Value, Error>;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    NotFound,
    Server,
    Rpc(i32, &'static str),
}

impl Error {
    pub fn response(self, id: Value) -> Value {
        let (code, message) = match self {
            Self::Invalid => (-32602, "Invalid params"),
            Self::NotFound => (-32601, "Method not found"),
            Self::Server => (-32000, "Server error"),
            Self::Rpc(code, msg) => (code, msg),
        };
        chat_protocol::failure(id, code, message)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        eprintln!("SQLite: {err}");
        Self::Server
    }
}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Invalid
    }
}
