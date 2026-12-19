//! Dispatch job specification, validation, and registry modules.

pub mod spec;

pub use spec::{
    DISPATCH_SPEC_VERSION, DispatchBatchSpec, DispatchJobSpec, DispatchKind, DispatchPlacement,
    MAX_DISPATCH_BATCH_JOBS, OnDoneSpec, WorktreeTarget, validate_env_map,
    validate_loopback_webhook,
};
