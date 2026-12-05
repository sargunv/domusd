pub mod config;
pub mod dashboard;
pub mod events;
pub mod graph;
pub mod guardrails;
pub mod lease;
pub mod traits;

pub use config::{
    AutomationFile, ConfigError, DashboardFile, DomusConfig, EntitySpec, GitMode, GroupSpec,
    HomeLocation, RoomSpec, SceneSpec, TemperatureUnit, TraitBinding,
};
pub use dashboard::{DashboardPage, DashboardSection, DashboardWidget};
pub use events::{
    BridgeMessage, DiscoveredDevice, DriverHealth, DriverStatus, EventPayload, KernelEvent,
    TraceSpan,
};
pub use graph::{
    AutomationManifest, AutomationState, AutomationTrigger, EntityScheduledChange, EntitySnapshot,
    EntityView, KernelState, SchedulePlan, ScheduledChange, ScheduledTransition, StateMutation,
    TraitMeta,
};
pub use guardrails::{GuardrailDecision, GuardrailRule, PolicyGuardrails};
pub use lease::{ExplainReport, Lease, LeaseArbitrator, LeasePriority, TraitExplanation};
pub use traits::{
    ButtonPress, MediaPlaybackState, ObservedTrait, TraitKind, TraitValue, ValueQuality,
};
