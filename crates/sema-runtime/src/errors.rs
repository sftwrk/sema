//! Control flow + typed runtime errors. No unwinding exceptions in Sema:
//! failures are typed error values; the interpreter threads them as `Flow`.

use crate::value::{ErrorVal, Value};
use std::rc::Rc;

#[derive(Debug)]
pub enum Flow {
    Return(Value),
    /// A `?` handed an `Err`/`None` back to the caller. Identical to `Return` everywhere except
    /// the declared-return check: a deliberate `return some_err_value` is a value the function
    /// meant to produce, while this is a failure it could not handle, and only the latter should
    /// be re-raised when the declared type cannot hold it.
    Propagate(Value),
    Break,
    Continue,
    /// Runtime failure carrying a typed error value.
    Error(RtError),
}

#[derive(Debug)]
pub struct RtError {
    pub value: Value,
    pub trace: Vec<String>,
    /// Raised where only a declaration span is known (a budget breach inside
    /// a `simulate` body): the nearest enclosing call expression appends its
    /// location and clears the flag, so the blame lands on the call site.
    pub pending_site: bool,
}

impl RtError {
    pub fn new(kind: &str, message: impl Into<String>) -> RtError {
        RtError::from_value(Value::error(kind, message))
    }
    pub fn from_value(value: Value) -> RtError {
        RtError {
            value,
            trace: Vec::new(),
            pending_site: false,
        }
    }
    /// A typed error whose payload fields are readable as attributes.
    pub fn with_fields(
        kind: &str,
        message: impl Into<String>,
        fields: Vec<(String, Value)>,
    ) -> RtError {
        RtError::from_value(Value::Error(Rc::new(ErrorVal {
            kind: kind.to_string(),
            message: message.into(),
            evidence: Vec::new(),
            fields,
        })))
    }
    pub fn with_evidence(kind: &str, message: impl Into<String>, evidence: Vec<Value>) -> RtError {
        RtError::from_value(Value::Error(Rc::new(ErrorVal {
            kind: kind.to_string(),
            message: message.into(),
            evidence,
            fields: Vec::new(),
        })))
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

    /// Suspension is a control disposition, even through typed task/parallel
    /// wrappers. It must never enter catch/restart/heal/fallback routing.
    pub(crate) fn suspension_kind(&self) -> Option<&'static str> {
        fn visit(value: &Value, depth: usize) -> Option<&'static str> {
            if depth >= crate::json::DEFAULT_LIMITS.depth {
                return Some("NeedsReconciliation");
            }
            match value {
                Value::Error(error) => {
                    let mut kind = match error.kind.as_str() {
                        "NeedsReconciliation" => return Some("NeedsReconciliation"),
                        "NeedsSignal" => Some("NeedsSignal"),
                        _ => None,
                    };
                    for (_, cause) in error.fields.iter().filter(|(name, _)| {
                        matches!(
                            name.as_str(),
                            "cause" | "causes" | "release_error" | "ownership_error"
                        )
                    }) {
                        match visit(cause, depth + 1) {
                            Some("NeedsReconciliation") => return Some("NeedsReconciliation"),
                            Some("NeedsSignal") => kind = Some("NeedsSignal"),
                            _ => {}
                        }
                    }
                    kind
                }
                Value::List(values) => {
                    let mut kind = None;
                    for value in values.borrow().iter() {
                        match visit(value, depth + 1) {
                            Some("NeedsReconciliation") => return Some("NeedsReconciliation"),
                            Some("NeedsSignal") => kind = Some("NeedsSignal"),
                            _ => {}
                        }
                    }
                    kind
                }
                _ => None,
            }
        }
        visit(&self.value, 0)
    }

    pub(crate) fn add_field(&mut self, name: &str, value: Value) {
        if let Value::Error(error) = &mut self.value {
            Rc::make_mut(error).fields.push((name.to_string(), value));
        }
    }
}

pub type ExecResult<T> = Result<T, Flow>;

pub fn rt_err<T>(kind: &str, message: impl Into<String>) -> ExecResult<T> {
    Err(Flow::Error(RtError::new(kind, message)))
}

/// Every typed error kind the runtime raises (`RtError` kinds): the names a
/// `Result[T, E]` annotation or an `except E` arm may use without declaring
/// them. This is the one registry — `sema check` resolves annotations against
/// it (`crate::resolve`); runtime contract tests exercise actual typed errors.
pub(crate) const ERROR_KINDS: &[&str] = &[
    "AgentDecodeError",
    "AgentSpecError",
    "ArgParseError",
    "AttributeError",
    "BinaryDecodeError",
    "BridgeArgumentError",
    "BridgeCompilerError",
    "BridgeConfigError",
    "BridgeDefinitionError",
    "BridgeError",
    "BridgeIoError",
    "BridgeProtocolError",
    "BridgeSourceError",
    "BridgeTimeout",
    "BridgeTypeError",
    "BudgetError",
    "BudgetExceeded",
    "CAbiError",
    "CAbiPlatformError",
    "CasError",
    "CasParseError",
    "CasProtocolError",
    "CasUnavailable",
    "CasWorkerError",
    "CircuitError",
    "CircuitStoreError",
    "ClauseError",
    "CodeError",
    "CodeTimeout",
    "CodecLimitError",
    "CompletionRejected",
    "ConfigError",
    "ConfigValidationError",
    "ContractViolation",
    "ControlFlowError",
    "CsvError",
    "CycleError",
    "DTypeError",
    "DbError",
    "DbProviderError",
    "DebugCancelled",
    "DebugInputUnavailable",
    "DebugProtocolError",
    "DebugUnsupported",
    "DecoratorError",
    "DefinitionError",
    "Denied",
    "DimensionError",
    "DivisionByZero",
    "DomainError",
    "EntryPointError",
    "FileHashError",
    "FormatError",
    "GovernanceError",
    "HashError",
    "HealConfigError",
    "IOError",
    "ImmutableBindingError",
    "IndexError",
    "InjectError",
    "InjectionError",
    "IoError",
    "JournalUnavailable",
    "JsError",
    "JsonError",
    "JudgeError",
    "KernelError",
    "KeyError",
    "LatexError",
    "LoopExhausted",
    "MathBridgeError",
    "MathError",
    "McpError",
    "ModelArgumentError",
    "ModelBindingError",
    "ModelCompletionCapExceeded",
    "ModelConfigError",
    "ModelError",
    "ModelGenerationError",
    "ModelInferenceError",
    "ModelLoadError",
    "ModelProviderError",
    "ModelResourceError",
    "ModelTokenizerChanged",
    "ModelUnavailable",
    "MonitorError",
    "NameError",
    "NativeDispatchError",
    "NeedsReconciliation",
    "NeedsSignal",
    "NetError",
    "NetTypeError",
    "ObservationError",
    "OcrError",
    "OverflowError",
    "ParallelError",
    "ParseError",
    "PhysicsError",
    "PortedError",
    "ProcError",
    "ProcTimeout",
    "ProofDecodeError",
    "ProofFailure",
    "ProtocolViolation",
    "PythonError",
    "PythonHandleError",
    "PythonNameError",
    "RedirectPolicyError",
    "RegexError",
    "ReleaseError",
    "RemoteModelResourceError",
    "RepairExhausted",
    "RequestPlanningUnavailable",
    "ResourceAdmissionRejected",
    "ResourceLimit",
    "RetryRollbackError",
    "RetrySnapshotError",
    "RuntimeError",
    "SemanticInputError",
    "SemanticJudgeUnavailable",
    "SemanticsViolation",
    "ServiceBindingError",
    "ServiceDeadlineExceeded",
    "ServiceDecodeError",
    "ServiceError",
    "ServiceImplementationError",
    "ServiceRemoteError",
    "ServiceRequestError",
    "ServiceUnavailable",
    "ServiceUnreachable",
    "ServiceVersionSkew",
    "ShapeError",
    "SignalContextError",
    "SignalDecodeError",
    "SignalIdentityError",
    "SignalIntegrityError",
    "SignalSchemaError",
    "SignalStoreError",
    "SimulationFailed",
    "SimulationUnavailable",
    "SingletonConflict",
    "SkillEncodingError",
    "SkillFormatError",
    "SkillIoError",
    "SkillPathError",
    "SkillResourceError",
    "SkillTypeError",
    "SolveError",
    "StabilityError",
    "StrictDegrade",
    "SttError",
    "SyntaxError",
    "TaskCancelled",
    "TaskError",
    "TomlError",
    "ToolArgumentsError",
    "ToolProtocolError",
    "ToolResultTypeError",
    "TransportError",
    "TypeError",
    "UnitError",
    "UnknownUniverse",
    "Unsatisfiable",
    "UnsupportedError",
    "UnsupportedTheory",
    "ValueEncodingError",
    "ValueError",
    "VerifierEnvelopeExceeded",
    "VerifierEnvelopeUnavailable",
    "VisionError",
    "VqaError",
];
