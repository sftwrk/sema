//! Control flow + typed runtime errors. No unwinding exceptions in Sema:
//! failures are typed error values; the interpreter threads them as `Flow`.

use crate::value::{ErrorVal, Value};
use std::rc::Rc;

#[derive(Debug)]
pub enum Flow {
    Return(Value),
    Break,
    Continue,
    /// Runtime failure carrying a typed error value.
    Error(RtError),
}

#[derive(Debug)]
pub struct RtError {
    pub value: Value,
    pub trace: Vec<String>,
}

impl RtError {
    pub fn new(kind: &str, message: impl Into<String>) -> RtError {
        RtError {
            value: Value::error(kind, message),
            trace: Vec::new(),
        }
    }
    pub fn with_evidence(kind: &str, message: impl Into<String>, evidence: Vec<Value>) -> RtError {
        RtError {
            value: Value::Error(Rc::new(ErrorVal {
                kind: kind.to_string(),
                message: message.into(),
                evidence,
            })),
            trace: Vec::new(),
        }
    }
    pub fn kind(&self) -> String {
        match &self.value {
            Value::Error(e) => e.kind.clone(),
            other => other.type_name(),
        }
    }
    pub fn message(&self) -> String {
        match &self.value {
            Value::Error(e) => e.message.clone(),
            other => other.display(),
        }
    }
}

pub type ExecResult<T> = Result<T, Flow>;

pub fn rt_err<T>(kind: &str, message: impl Into<String>) -> ExecResult<T> {
    Err(Flow::Error(RtError::new(kind, message)))
}
