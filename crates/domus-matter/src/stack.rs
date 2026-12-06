//! Live `rs-matter` Ethernet bridge runtime (UDP 5540 + mDNS + persistent
//! fabrics + dynamic bridged endpoints for `domusd` entities).

use std::future::{Future, poll_fn};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::task::{Context, Wake, Waker};
use std::time::Duration;

use anyhow::Result;
use domus_core::{TraitValue, ValueQuality};
use rs_matter::crypto::{Crypto, TEST_DAC_PRIVKEY, default_crypto};
use rs_matter::dm::clusters::basic_info::BasicInfoConfig;
use rs_matter::dm::clusters::decl::{
    boolean_state, bridged_device_basic_information, color_control, level_control, on_off,
};
use rs_matter::dm::clusters::desc::{ClusterHandler as _, DescHandler};
use rs_matter::dm::clusters::eth_diag::EthDiag;
use rs_matter::dm::clusters::gen_diag::{NetifDiag, NetifInfo};
use rs_matter::dm::networks::NetChangeNotif;
use rs_matter::dm::networks::eth::EthNetwork;
use rs_matter::dm::networks::unix::UnixNetifs;
use rs_matter::dm::{
    Async, AttrId, Cluster, ClusterId, Dataver, EmptyHandler, Endpoint, EndptId, HandlerContext,
    InvokeContext, Metadata, Node, ReadContext, WriteContext,
};
use rs_matter::error::{Error, ErrorCode};
use rs_matter::pairing::{BasicCommData, DevCommData, Spake2pVerifierPassword};
use rs_matter::persist::DirKvBlobStore;
use rs_matter::sc::pase::MAX_COMM_WINDOW_TIMEOUT_SECS;
use rs_matter::stack::MatterStack;
use rs_matter::stack::eth::PreexistingEthernet;
use rs_matter::stack::net::std::StdNetStack;
use rs_matter::test_device::TEST_DEV_ATT;
use rs_matter::tlv::{Nullable, TLVBuilderParent, Utf8StrBuilder};
use rs_matter::transport::network::mdns::builtin::BuiltinMdns;
use rs_matter::{Matter, devices, with};
use tokio::sync::{Mutex as AsyncMutex, RwLock as AsyncRwLock, mpsc, oneshot};
use tracing::{info, warn};

use crate::{
    MatterBridgeConfig, MatterBridgeStatus, MatterDeviceType, MatterEndpoint, MatterInboundCommand,
};

/// 128 KiB bump allocator for `rs-matter-stack` futures on Linux.
const STACK_BUMP_SIZE: usize = 128 * 1024;
const MIN_COLOR_TEMP_MIREDS: u16 = 111; // ~9000K
const MAX_COLOR_TEMP_MIREDS: u16 = 667; // ~1500K
const MIN_KELVIN: u16 = 1500;
const MAX_KELVIN: u16 = 9000;

/// Control messages from `MatterBridge` handle into the live `rs-matter` stack.
pub(crate) enum BridgeControl {
    AttrChanged {
        endpoint_id: EndptId,
        cluster_id: ClusterId,
        attr_id: AttrId,
    },
    EndpointsReloaded,
    OpenCommissioningWindow(oneshot::Sender<Result<(), String>>),
    #[cfg(test)]
    Shutdown,
}

/// Mutable runtime state of a single bridged Matter endpoint.
#[derive(Debug, Clone)]
pub(crate) struct BridgedEndpointState {
    pub endpoint_id: u16,
    pub entity_id: String,
    pub name: String,
    pub room: String,
    pub unique_id: String,
    pub device_type: MatterDeviceType,
    pub on: bool,
    pub level: u8,
    pub color_temp_mireds: u16,
    pub contact_open: bool,
    pub reachable: bool,
}

impl BridgedEndpointState {
    pub(crate) fn from_endpoint(ep: &MatterEndpoint) -> Self {
        Self {
            endpoint_id: ep.endpoint_id,
            entity_id: ep.entity_id.clone(),
            name: ep.name.clone(),
            room: ep.room.clone(),
            unique_id: make_unique_id(&ep.entity_id),
            device_type: ep.device_type,
            on: false,
            level: 254,
            color_temp_mireds: kelvin_to_mireds(3000),
            contact_open: false,
            reachable: true,
        }
    }
}

/// Shared state read by `rs-matter` cluster handlers and updated by `domusd`.
#[derive(Debug)]
pub(crate) struct SharedBridgeState {
    pub endpoints: Vec<BridgedEndpointState>,
    pub dataver_bridged_info: u32,
    pub dataver_on_off: u32,
    pub dataver_level: u32,
    pub dataver_color: u32,
    pub dataver_contact: u32,
}

impl Default for SharedBridgeState {
    fn default() -> Self {
        Self {
            endpoints: Vec::new(),
            dataver_bridged_info: 1,
            dataver_on_off: 1,
            dataver_level: 1,
            dataver_color: 1,
            dataver_contact: 1,
        }
    }
}

impl SharedBridgeState {
    pub(crate) fn from_endpoints(endpoints: &[MatterEndpoint]) -> Self {
        Self {
            endpoints: endpoints
                .iter()
                .map(BridgedEndpointState::from_endpoint)
                .collect(),
            ..Self::default()
        }
    }

    pub(crate) fn by_endpoint_id(&self, ep_id: EndptId) -> Option<&BridgedEndpointState> {
        self.endpoints.iter().find(|e| e.endpoint_id == ep_id)
    }

    pub(crate) fn by_endpoint_id_mut(
        &mut self,
        ep_id: EndptId,
    ) -> Option<&mut BridgedEndpointState> {
        self.endpoints.iter_mut().find(|e| e.endpoint_id == ep_id)
    }

    pub(crate) fn by_entity_id_mut(
        &mut self,
        entity_id: &str,
    ) -> Option<&mut BridgedEndpointState> {
        self.endpoints.iter_mut().find(|e| e.entity_id == entity_id)
    }

    /// Merge updated `MatterEndpoint` list while preserving live attribute state
    /// for entities that remain exposed.
    pub(crate) fn merge_endpoints(&mut self, next: &[MatterEndpoint]) {
        let mut updated = Vec::with_capacity(next.len());
        for ep in next {
            if let Some(prev) = self.endpoints.iter().find(|p| p.entity_id == ep.entity_id) {
                let mut cloned = prev.clone();
                cloned.endpoint_id = ep.endpoint_id;
                cloned.name = ep.name.clone();
                cloned.room = ep.room.clone();
                cloned.device_type = ep.device_type;
                updated.push(cloned);
            } else {
                updated.push(BridgedEndpointState::from_endpoint(ep));
            }
        }
        self.endpoints = updated;
    }
}

pub(crate) fn pct_to_matter_level(pct: f32) -> u8 {
    if !pct.is_finite() || pct <= 0.0 {
        return 1;
    }
    ((pct.clamp(0.0, 100.0) / 100.0) * 254.0)
        .round()
        .clamp(1.0, 254.0) as u8
}

pub(crate) fn matter_level_to_pct(level: u8) -> f32 {
    let pct = (f32::from(level) / 254.0) * 100.0;
    (pct * 10.0).round() / 10.0
}

pub(crate) fn kelvin_to_mireds(kelvin: u16) -> u16 {
    let k = u32::from(kelvin.clamp(MIN_KELVIN, MAX_KELVIN));
    (1_000_000 / k).clamp(
        u32::from(MIN_COLOR_TEMP_MIREDS),
        u32::from(MAX_COLOR_TEMP_MIREDS),
    ) as u16
}

pub(crate) fn mireds_to_kelvin(mireds: u16) -> u16 {
    let m = u32::from(mireds.clamp(MIN_COLOR_TEMP_MIREDS, MAX_COLOR_TEMP_MIREDS));
    (1_000_000 / m).clamp(u32::from(MIN_KELVIN), u32::from(MAX_KELVIN)) as u16
}

/// Produce a deterministic `UniqueID` <= 32 ASCII chars per Matter spec.
fn make_unique_id(entity_id: &str) -> String {
    if entity_id.len() <= 32 {
        return entity_id.to_string();
    }
    // FNV-1a 64-bit suffix keeps uniqueness within 32 chars.
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in entity_id.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let prefix: String = entity_id.chars().take(15).collect();
    format!("{prefix}-{hash:016x}")
}

fn truncate_str(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

// --- Static Matter cluster & device-type metadata ---

const BRIDGED_INFO_CLUSTER: Cluster<'static> = bridged_device_basic_information::FULL_CLUSTER
    .with_attrs(with!(
        required;
        bridged_device_basic_information::AttributeId::VendorName
            | bridged_device_basic_information::AttributeId::ProductName
            | bridged_device_basic_information::AttributeId::NodeLabel
            | bridged_device_basic_information::AttributeId::Reachable
            | bridged_device_basic_information::AttributeId::UniqueID
    ))
    .with_cmds(with!());

const ON_OFF_CLUSTER: Cluster<'static> = on_off::FULL_CLUSTER
    .with_attrs(with!(required))
    .with_cmds(with!(
        on_off::CommandId::Off
            | on_off::CommandId::On
            | on_off::CommandId::Toggle
            | on_off::CommandId::OffWithEffect
    ));

const LEVEL_CONTROL_CLUSTER: Cluster<'static> = level_control::FULL_CLUSTER
    .with_features(level_control::Feature::ON_OFF.bits() | level_control::Feature::LIGHTING.bits())
    .with_attrs(with!(
        required;
        level_control::AttributeId::MinLevel | level_control::AttributeId::MaxLevel
    ))
    .with_cmds(with!(
        level_control::CommandId::MoveToLevel
            | level_control::CommandId::MoveToLevelWithOnOff
            | level_control::CommandId::Step
            | level_control::CommandId::StepWithOnOff
            | level_control::CommandId::Stop
            | level_control::CommandId::StopWithOnOff
    ));

const COLOR_CONTROL_CLUSTER: Cluster<'static> = color_control::FULL_CLUSTER
    .with_features(color_control::Feature::COLOR_TEMPERATURE.bits())
    .with_attrs(with!(
        required;
        color_control::AttributeId::ColorTemperatureMireds
            | color_control::AttributeId::ColorTempPhysicalMinMireds
            | color_control::AttributeId::ColorTempPhysicalMaxMireds
    ))
    .with_cmds(with!(
        color_control::CommandId::MoveToColorTemperature | color_control::CommandId::StopMoveStep
    ));

const BOOLEAN_STATE_CLUSTER: Cluster<'static> = boolean_state::FULL_CLUSTER
    .with_attrs(with!(required))
    .with_cmds(with!());

const AGGREGATOR_DEVICE_TYPES: &[rs_matter::dm::DeviceType] = &[devices::DEV_TYPE_AGGREGATOR];
const AGGREGATOR_CLUSTERS: &[Cluster<'static>] = &[DescHandler::CLUSTER];

const ON_OFF_LIGHT_TYPES: &[rs_matter::dm::DeviceType] = &[
    devices::DEV_TYPE_BRIDGED_NODE,
    devices::DEV_TYPE_ON_OFF_LIGHT,
];
const ON_OFF_PLUG_TYPES: &[rs_matter::dm::DeviceType] = &[
    devices::DEV_TYPE_BRIDGED_NODE,
    devices::DEV_TYPE_ON_OFF_PLUG_IN_UNIT,
];
const DIMMABLE_LIGHT_TYPES: &[rs_matter::dm::DeviceType] = &[
    devices::DEV_TYPE_BRIDGED_NODE,
    devices::DEV_TYPE_DIMMABLE_LIGHT,
];
const COLOR_TEMP_LIGHT_TYPES: &[rs_matter::dm::DeviceType] = &[
    devices::DEV_TYPE_BRIDGED_NODE,
    devices::DEV_TYPE_COLOR_TEMPERATURE_LIGHT,
];
const CONTACT_SENSOR_TYPES: &[rs_matter::dm::DeviceType] = &[
    devices::DEV_TYPE_BRIDGED_NODE,
    devices::DEV_TYPE_CONTACT_SENSOR,
];

const ON_OFF_CLUSTERS: &[Cluster<'static>] =
    &[DescHandler::CLUSTER, BRIDGED_INFO_CLUSTER, ON_OFF_CLUSTER];
const DIMMABLE_CLUSTERS: &[Cluster<'static>] = &[
    DescHandler::CLUSTER,
    BRIDGED_INFO_CLUSTER,
    ON_OFF_CLUSTER,
    LEVEL_CONTROL_CLUSTER,
];
const COLOR_TEMP_CLUSTERS: &[Cluster<'static>] = &[
    DescHandler::CLUSTER,
    BRIDGED_INFO_CLUSTER,
    ON_OFF_CLUSTER,
    LEVEL_CONTROL_CLUSTER,
    COLOR_CONTROL_CLUSTER,
];
const CONTACT_CLUSTERS: &[Cluster<'static>] = &[
    DescHandler::CLUSTER,
    BRIDGED_INFO_CLUSTER,
    BOOLEAN_STATE_CLUSTER,
];

fn device_types_for(dt: MatterDeviceType) -> &'static [rs_matter::dm::DeviceType] {
    match dt {
        MatterDeviceType::OnOffLight => ON_OFF_LIGHT_TYPES,
        MatterDeviceType::DimmableLight => DIMMABLE_LIGHT_TYPES,
        MatterDeviceType::ColorTemperatureLight => COLOR_TEMP_LIGHT_TYPES,
        MatterDeviceType::OnOffPlugInUnit => ON_OFF_PLUG_TYPES,
        MatterDeviceType::ContactSensor => CONTACT_SENSOR_TYPES,
        // Unsupported app clusters fall back to simple OnOffPlugInUnit if exposed.
        MatterDeviceType::Thermostat | MatterDeviceType::AirQualitySensor => ON_OFF_PLUG_TYPES,
    }
}

fn clusters_for(dt: MatterDeviceType) -> &'static [Cluster<'static>] {
    match dt {
        MatterDeviceType::OnOffLight
        | MatterDeviceType::OnOffPlugInUnit
        | MatterDeviceType::Thermostat
        | MatterDeviceType::AirQualitySensor => ON_OFF_CLUSTERS,
        MatterDeviceType::DimmableLight => DIMMABLE_CLUSTERS,
        MatterDeviceType::ColorTemperatureLight => COLOR_TEMP_CLUSTERS,
        MatterDeviceType::ContactSensor => CONTACT_CLUSTERS,
    }
}

/// Dynamic `Metadata` provider backed by `SharedBridgeState`.
struct BridgeMetadata {
    state: Arc<RwLock<SharedBridgeState>>,
}

impl Metadata for BridgeMetadata {
    fn access<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&Node<'_>) -> R,
    {
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut endpoints: Vec<Endpoint<'_>> = Vec::with_capacity(guard.endpoints.len() + 2);
        endpoints.push(MatterStack::<STACK_BUMP_SIZE, EthNetwork<'static>>::eth_root_endpoint());
        endpoints.push(Endpoint::new(
            1,
            AGGREGATOR_DEVICE_TYPES,
            AGGREGATOR_CLUSTERS,
        ));
        for ep in &guard.endpoints {
            endpoints.push(Endpoint::new(
                ep.endpoint_id,
                device_types_for(ep.device_type),
                clusters_for(ep.device_type),
            ));
        }
        let node = Node {
            endpoints: &endpoints,
        };
        f(&node)
    }
}

// --- Dynamic Cluster Handlers ---

struct BridgedBasicInfoHandler<'a> {
    state: Arc<RwLock<SharedBridgeState>>,
    matter: &'a Matter<'a>,
    status: Arc<AsyncRwLock<MatterBridgeStatus>>,
    control_rx: AsyncMutex<mpsc::UnboundedReceiver<BridgeControl>>,
    lan_summary: Option<String>,
}

impl<'a> BridgedBasicInfoHandler<'a> {
    fn new(
        state: Arc<RwLock<SharedBridgeState>>,
        matter: &'a Matter<'a>,
        status: Arc<AsyncRwLock<MatterBridgeStatus>>,
        control_rx: mpsc::UnboundedReceiver<BridgeControl>,
        lan_summary: Option<String>,
    ) -> Self {
        Self {
            state,
            matter,
            status,
            control_rx: AsyncMutex::new(control_rx),
            lan_summary,
        }
    }

    async fn sync_status(&self, listening: bool) {
        let fabrics = self
            .matter
            .with_state(|st| st.fabrics.iter().count().min(u8::MAX as usize) as u8);
        let comm_open = self.matter.comm_window_state().is_open();
        let mut st = self.status.write().await;
        st.listening = listening;
        st.commissioned_fabrics = fabrics;
        st.commissioning_open = comm_open;
        if self.lan_summary.is_some() {
            st.interface = self.lan_summary.clone();
        }
    }
}

impl bridged_device_basic_information::ClusterHandler for BridgedBasicInfoHandler<'_> {
    const CLUSTER: Cluster<'static> = BRIDGED_INFO_CLUSTER;

    fn dataver(&self) -> u32 {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .dataver_bridged_info
    }

    fn dataver_changed(&self) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.dataver_bridged_info = guard.dataver_bridged_info.wrapping_add(1);
    }

    async fn run(&self, ctx: impl HandlerContext) -> Result<(), Error> {
        self.sync_status(true).await;
        info!(
            interface = self.lan_summary.as_deref().unwrap_or("auto"),
            "Matter bridge stack listening (UDP + mDNS active)"
        );

        let mut rx = self.control_rx.lock().await;
        let mut ticker = tokio::time::interval(Duration::from_secs(2));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    self.sync_status(true).await;
                }
                msg = rx.recv() => {
                    match msg {
                        Some(BridgeControl::AttrChanged { endpoint_id, cluster_id, attr_id }) => {
                            ctx.notify_attr_changed(endpoint_id, cluster_id, attr_id);
                        }
                        Some(BridgeControl::EndpointsReloaded) => {
                            self.dataver_changed();
                            ctx.notify_endpoint_changed(1);
                            ctx.notify_all_changed();
                        }
                        Some(BridgeControl::OpenCommissioningWindow(reply)) => {
                            let res = if self.matter.comm_window_state().is_open() {
                                Ok(())
                            } else {
                                self.matter
                                    .open_basic_comm_window(
                                        MAX_COMM_WINDOW_TIMEOUT_SECS,
                                        ctx.crypto(),
                                        &ctx,
                                    )
                                    .map_err(|e| format!("{e:?}"))
                            };
                            self.sync_status(true).await;
                            let _ = reply.send(res);
                        }
                        #[cfg(test)]
                        Some(BridgeControl::Shutdown) => {
                            self.sync_status(false).await;
                            return Ok(());
                        }
                        None => {
                            // Control sender dropped; keep pending so stack stays up.
                            std::future::pending::<()>().await;
                        }
                    }
                }
            }
        }
    }

    fn vendor_name<P: TLVBuilderParent>(
        &self,
        _ctx: impl ReadContext,
        builder: Utf8StrBuilder<P>,
    ) -> Result<P, Error> {
        Ok(builder.set("domusd")?)
    }

    fn product_name<P: TLVBuilderParent>(
        &self,
        ctx: impl ReadContext,
        builder: Utf8StrBuilder<P>,
    ) -> Result<P, Error> {
        let ep_id = ctx.attr().endpoint_id;
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let label = guard
            .by_endpoint_id(ep_id)
            .map(|e| format!("{} ({:?})", e.room, e.device_type))
            .unwrap_or_else(|| "Bridged Device".to_string());
        Ok(builder.set(truncate_str(&label, 32))?)
    }

    fn node_label<P: TLVBuilderParent>(
        &self,
        ctx: impl ReadContext,
        builder: Utf8StrBuilder<P>,
    ) -> Result<P, Error> {
        let ep_id = ctx.attr().endpoint_id;
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let name = guard
            .by_endpoint_id(ep_id)
            .map(|e| e.name.as_str())
            .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
        Ok(builder.set(truncate_str(name, 32))?)
    }

    fn reachable(&self, ctx: impl ReadContext) -> Result<bool, Error> {
        let ep_id = ctx.attr().endpoint_id;
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ep = guard
            .by_endpoint_id(ep_id)
            .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
        Ok(ep.reachable)
    }

    fn unique_id<P: TLVBuilderParent>(
        &self,
        ctx: impl ReadContext,
        builder: Utf8StrBuilder<P>,
    ) -> Result<P, Error> {
        let ep_id = ctx.attr().endpoint_id;
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ep = guard
            .by_endpoint_id(ep_id)
            .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
        Ok(builder.set(truncate_str(&ep.unique_id, 32))?)
    }

    fn handle_keep_active(
        &self,
        _ctx: impl InvokeContext,
        _request: bridged_device_basic_information::KeepActiveRequest<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }
}

struct BridgedOnOffHandler {
    state: Arc<RwLock<SharedBridgeState>>,
    cmd_tx: mpsc::Sender<MatterInboundCommand>,
}

impl BridgedOnOffHandler {
    fn set_on(&self, ctx: impl InvokeContext, on: bool, reason: &str) -> Result<(), Error> {
        let ep_id = ctx.cmd().endpoint_id;
        let entity_id = {
            let mut guard = self
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ep = guard
                .by_endpoint_id_mut(ep_id)
                .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
            ep.on = on;
            let id = ep.entity_id.clone();
            guard.dataver_on_off = guard.dataver_on_off.wrapping_add(1);
            id
        };
        ctx.notify_attr_changed(ep_id, ON_OFF_CLUSTER.id, on_off::AttributeId::OnOff as _);
        let _ = self.cmd_tx.try_send(MatterInboundCommand {
            entity_id,
            desired: TraitValue::Switchable { on },
            reason: reason.to_string(),
        });
        Ok(())
    }
}

impl on_off::ClusterHandler for BridgedOnOffHandler {
    const CLUSTER: Cluster<'static> = ON_OFF_CLUSTER;

    fn dataver(&self) -> u32 {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .dataver_on_off
    }

    fn dataver_changed(&self) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.dataver_on_off = guard.dataver_on_off.wrapping_add(1);
    }

    fn on_off(&self, ctx: impl ReadContext) -> Result<bool, Error> {
        let ep_id = ctx.attr().endpoint_id;
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ep = guard
            .by_endpoint_id(ep_id)
            .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
        Ok(ep.on)
    }

    fn handle_off(&self, ctx: impl InvokeContext) -> Result<(), Error> {
        self.set_on(ctx, false, "matter: off")
    }

    fn handle_on(&self, ctx: impl InvokeContext) -> Result<(), Error> {
        self.set_on(ctx, true, "matter: on")
    }

    fn handle_toggle(&self, ctx: impl InvokeContext) -> Result<(), Error> {
        let ep_id = ctx.cmd().endpoint_id;
        let next = {
            let guard = self
                .state
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ep = guard
                .by_endpoint_id(ep_id)
                .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
            !ep.on
        };
        self.set_on(ctx, next, "matter: toggle")
    }

    fn handle_off_with_effect(
        &self,
        ctx: impl InvokeContext,
        _request: on_off::OffWithEffectRequest<'_>,
    ) -> Result<(), Error> {
        self.set_on(ctx, false, "matter: off_with_effect")
    }

    fn handle_on_with_recall_global_scene(&self, ctx: impl InvokeContext) -> Result<(), Error> {
        self.set_on(ctx, true, "matter: on")
    }

    fn handle_on_with_timed_off(
        &self,
        ctx: impl InvokeContext,
        _request: on_off::OnWithTimedOffRequest<'_>,
    ) -> Result<(), Error> {
        self.set_on(ctx, true, "matter: on_with_timed_off")
    }
}

struct BridgedLevelControlHandler {
    state: Arc<RwLock<SharedBridgeState>>,
    cmd_tx: mpsc::Sender<MatterInboundCommand>,
}

impl BridgedLevelControlHandler {
    fn apply_level(
        &self,
        ctx: impl InvokeContext,
        raw_level: u8,
        with_on_off: bool,
    ) -> Result<(), Error> {
        let ep_id = ctx.cmd().endpoint_id;
        let turn_on = raw_level > 0;
        let clamped_level = raw_level.clamp(1, 254);
        let entity_id = {
            let mut guard = self
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ep = guard
                .by_endpoint_id_mut(ep_id)
                .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
            if turn_on || !with_on_off {
                ep.level = clamped_level;
            }
            if with_on_off {
                ep.on = turn_on;
            }
            let id = ep.entity_id.clone();
            guard.dataver_level = guard.dataver_level.wrapping_add(1);
            if with_on_off {
                guard.dataver_on_off = guard.dataver_on_off.wrapping_add(1);
            }
            id
        };
        ctx.notify_attr_changed(
            ep_id,
            LEVEL_CONTROL_CLUSTER.id,
            level_control::AttributeId::CurrentLevel as _,
        );
        if with_on_off {
            ctx.notify_attr_changed(ep_id, ON_OFF_CLUSTER.id, on_off::AttributeId::OnOff as _);
            let _ = self.cmd_tx.try_send(MatterInboundCommand {
                entity_id: entity_id.clone(),
                desired: TraitValue::Switchable { on: turn_on },
                reason: "matter: level_with_on_off".to_string(),
            });
        }
        if turn_on || !with_on_off {
            let pct = matter_level_to_pct(clamped_level);
            let _ = self.cmd_tx.try_send(MatterInboundCommand {
                entity_id,
                desired: TraitValue::Dimmable {
                    brightness_pct: pct,
                },
                reason: format!("matter: level {pct:.0}%"),
            });
        }
        Ok(())
    }

    fn apply_step(
        &self,
        ctx: impl InvokeContext,
        step_mode: level_control::StepModeEnum,
        step_size: u8,
        with_on_off: bool,
    ) -> Result<(), Error> {
        let ep_id = ctx.cmd().endpoint_id;
        let cur = {
            let guard = self
                .state
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ep = guard
                .by_endpoint_id(ep_id)
                .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
            ep.level
        };
        let next = match step_mode {
            level_control::StepModeEnum::Up => cur.saturating_add(step_size).min(254),
            level_control::StepModeEnum::Down => cur.saturating_sub(step_size),
        };
        self.apply_level(ctx, next, with_on_off)
    }
}

impl level_control::ClusterHandler for BridgedLevelControlHandler {
    const CLUSTER: Cluster<'static> = LEVEL_CONTROL_CLUSTER;

    fn dataver(&self) -> u32 {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .dataver_level
    }

    fn dataver_changed(&self) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.dataver_level = guard.dataver_level.wrapping_add(1);
    }

    fn current_level(&self, ctx: impl ReadContext) -> Result<Nullable<u8>, Error> {
        let ep_id = ctx.attr().endpoint_id;
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ep = guard
            .by_endpoint_id(ep_id)
            .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
        Ok(Nullable::some(ep.level))
    }

    fn min_level(&self, _ctx: impl ReadContext) -> Result<u8, Error> {
        Ok(1)
    }

    fn max_level(&self, _ctx: impl ReadContext) -> Result<u8, Error> {
        Ok(254)
    }

    fn options(&self, _ctx: impl ReadContext) -> Result<level_control::OptionsBitmap, Error> {
        Ok(level_control::OptionsBitmap::empty())
    }

    fn on_level(&self, _ctx: impl ReadContext) -> Result<Nullable<u8>, Error> {
        Ok(Nullable::none())
    }

    fn set_options(
        &self,
        _ctx: impl WriteContext,
        _value: level_control::OptionsBitmap,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn set_on_level(&self, _ctx: impl WriteContext, _value: Nullable<u8>) -> Result<(), Error> {
        Ok(())
    }

    fn handle_move_to_level(
        &self,
        ctx: impl InvokeContext,
        request: level_control::MoveToLevelRequest<'_>,
    ) -> Result<(), Error> {
        self.apply_level(ctx, request.level()?, false)
    }

    fn handle_move(
        &self,
        _ctx: impl InvokeContext,
        _request: level_control::MoveRequest<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn handle_step(
        &self,
        ctx: impl InvokeContext,
        request: level_control::StepRequest<'_>,
    ) -> Result<(), Error> {
        self.apply_step(ctx, request.step_mode()?, request.step_size()?, false)
    }

    fn handle_stop(
        &self,
        _ctx: impl InvokeContext,
        _request: level_control::StopRequest<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn handle_move_to_level_with_on_off(
        &self,
        ctx: impl InvokeContext,
        request: level_control::MoveToLevelWithOnOffRequest<'_>,
    ) -> Result<(), Error> {
        self.apply_level(ctx, request.level()?, true)
    }

    fn handle_move_with_on_off(
        &self,
        _ctx: impl InvokeContext,
        _request: level_control::MoveWithOnOffRequest<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn handle_step_with_on_off(
        &self,
        ctx: impl InvokeContext,
        request: level_control::StepWithOnOffRequest<'_>,
    ) -> Result<(), Error> {
        self.apply_step(ctx, request.step_mode()?, request.step_size()?, true)
    }

    fn handle_stop_with_on_off(
        &self,
        _ctx: impl InvokeContext,
        _request: level_control::StopWithOnOffRequest<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn handle_move_to_closest_frequency(
        &self,
        _ctx: impl InvokeContext,
        _request: level_control::MoveToClosestFrequencyRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }
}

struct BridgedColorControlHandler {
    state: Arc<RwLock<SharedBridgeState>>,
    cmd_tx: mpsc::Sender<MatterInboundCommand>,
}

impl color_control::ClusterHandler for BridgedColorControlHandler {
    const CLUSTER: Cluster<'static> = COLOR_CONTROL_CLUSTER;

    fn dataver(&self) -> u32 {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .dataver_color
    }

    fn dataver_changed(&self) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.dataver_color = guard.dataver_color.wrapping_add(1);
    }

    fn color_temperature_mireds(&self, ctx: impl ReadContext) -> Result<u16, Error> {
        let ep_id = ctx.attr().endpoint_id;
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ep = guard
            .by_endpoint_id(ep_id)
            .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
        Ok(ep.color_temp_mireds)
    }

    fn color_temp_physical_min_mireds(&self, _ctx: impl ReadContext) -> Result<u16, Error> {
        Ok(MIN_COLOR_TEMP_MIREDS)
    }

    fn color_temp_physical_max_mireds(&self, _ctx: impl ReadContext) -> Result<u16, Error> {
        Ok(MAX_COLOR_TEMP_MIREDS)
    }

    fn color_mode(&self, _ctx: impl ReadContext) -> Result<color_control::ColorModeEnum, Error> {
        Ok(color_control::ColorModeEnum::ColorTemperatureMireds)
    }

    fn options(&self, _ctx: impl ReadContext) -> Result<color_control::OptionsBitmap, Error> {
        Ok(color_control::OptionsBitmap::empty())
    }

    fn number_of_primaries(&self, _ctx: impl ReadContext) -> Result<Nullable<u8>, Error> {
        Ok(Nullable::none())
    }

    fn enhanced_color_mode(
        &self,
        _ctx: impl ReadContext,
    ) -> Result<color_control::EnhancedColorModeEnum, Error> {
        Ok(color_control::EnhancedColorModeEnum::ColorTemperatureMireds)
    }

    fn color_capabilities(
        &self,
        _ctx: impl ReadContext,
    ) -> Result<color_control::ColorCapabilitiesBitmap, Error> {
        Ok(color_control::ColorCapabilitiesBitmap::COLOR_TEMPERATURE)
    }

    fn set_options(
        &self,
        _ctx: impl WriteContext,
        _value: color_control::OptionsBitmap,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn handle_move_to_hue(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::MoveToHueRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_move_hue(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::MoveHueRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_step_hue(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::StepHueRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_move_to_saturation(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::MoveToSaturationRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_move_saturation(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::MoveSaturationRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_step_saturation(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::StepSaturationRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_move_to_hue_and_saturation(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::MoveToHueAndSaturationRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_move_to_color(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::MoveToColorRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_move_color(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::MoveColorRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_step_color(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::StepColorRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_move_to_color_temperature(
        &self,
        ctx: impl InvokeContext,
        request: color_control::MoveToColorTemperatureRequest<'_>,
    ) -> Result<(), Error> {
        let ep_id = ctx.cmd().endpoint_id;
        let mireds = request
            .color_temperature_mireds()?
            .clamp(MIN_COLOR_TEMP_MIREDS, MAX_COLOR_TEMP_MIREDS);
        let kelvin = mireds_to_kelvin(mireds);
        let entity_id = {
            let mut guard = self
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ep = guard
                .by_endpoint_id_mut(ep_id)
                .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
            ep.color_temp_mireds = mireds;
            let id = ep.entity_id.clone();
            guard.dataver_color = guard.dataver_color.wrapping_add(1);
            id
        };
        ctx.notify_attr_changed(
            ep_id,
            COLOR_CONTROL_CLUSTER.id,
            color_control::AttributeId::ColorTemperatureMireds as _,
        );
        let _ = self.cmd_tx.try_send(MatterInboundCommand {
            entity_id,
            desired: TraitValue::ColorTemp { kelvin },
            reason: format!("matter: color temp {kelvin}K"),
        });
        Ok(())
    }

    fn handle_enhanced_move_to_hue(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::EnhancedMoveToHueRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_enhanced_move_hue(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::EnhancedMoveHueRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_enhanced_step_hue(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::EnhancedStepHueRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_enhanced_move_to_hue_and_saturation(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::EnhancedMoveToHueAndSaturationRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_color_loop_set(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::ColorLoopSetRequest<'_>,
    ) -> Result<(), Error> {
        Err(ErrorCode::InvalidCommand.into())
    }

    fn handle_stop_move_step(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::StopMoveStepRequest<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn handle_move_color_temperature(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::MoveColorTemperatureRequest<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn handle_step_color_temperature(
        &self,
        _ctx: impl InvokeContext,
        _request: color_control::StepColorTemperatureRequest<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }
}

struct BridgedBooleanStateHandler {
    state: Arc<RwLock<SharedBridgeState>>,
}

impl boolean_state::ClusterHandler for BridgedBooleanStateHandler {
    const CLUSTER: Cluster<'static> = BOOLEAN_STATE_CLUSTER;

    fn dataver(&self) -> u32 {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .dataver_contact
    }

    fn dataver_changed(&self) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.dataver_contact = guard.dataver_contact.wrapping_add(1);
    }

    fn state_value(&self, ctx: impl ReadContext) -> Result<bool, Error> {
        let ep_id = ctx.attr().endpoint_id;
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ep = guard
            .by_endpoint_id(ep_id)
            .ok_or_else(|| Error::new(ErrorCode::EndpointNotFound))?;
        // Per Matter Contact Sensor spec: true = closed/contact, false = open.
        Ok(!ep.contact_open)
    }
}

// --- LAN interface filtering for mDNS & NetifDiag ---

pub(crate) fn is_virtual_or_vpn_interface(name: &str) -> bool {
    name == "lo"
        || name.starts_with("tailscale")
        || name.starts_with("podman")
        || name.starts_with("docker")
        || name.starts_with("veth")
        || name.starts_with("br-")
        || name.starts_with("cni")
        || name.starts_with("virbr")
        || name.starts_with("wg")
        || name.starts_with("utun")
}

#[derive(Clone, Debug)]
struct LanNetifs {
    preferred: Option<String>,
}

impl LanNetifs {
    fn summary(&self) -> Option<String> {
        let mut chosen: Option<String> = None;
        let _ = self.netifs(&mut |ni| {
            if chosen.is_none() && ni.operational {
                let ip4 = ni
                    .ipv4_addrs
                    .first()
                    .copied()
                    .unwrap_or(Ipv4Addr::UNSPECIFIED);
                let ip6 = ni
                    .ipv6_addrs
                    .iter()
                    .find(|a| !a.is_unspecified() && !a.is_loopback() && !a.is_unicast_link_local())
                    .or_else(|| ni.ipv6_addrs.first());
                let desc = match (ip4.is_unspecified(), ip6) {
                    (false, Some(v6)) => format!("{} ({ip4}, {v6})", ni.name),
                    (false, None) => format!("{} ({ip4})", ni.name),
                    (true, Some(v6)) => format!("{} ({v6})", ni.name),
                    (true, None) => ni.name.to_string(),
                };
                chosen = Some(desc);
            }
            Ok(())
        });
        chosen
    }
}

impl NetifDiag for LanNetifs {
    fn netifs(&self, f: &mut dyn FnMut(&NetifInfo) -> Result<(), Error>) -> Result<(), Error> {
        let all = UnixNetifs.get()?;
        let mut matched_any = false;
        for ni in &all {
            let keep = match &self.preferred {
                Some(want) => ni.name == *want,
                None => !is_virtual_or_vpn_interface(&ni.name),
            };
            if keep {
                matched_any = true;
                f(&ni.to_netif_info())?;
            }
        }
        if !matched_any {
            // Fallback to all interfaces if filter matched nothing (e.g. inside isolated container).
            for ni in &all {
                f(&ni.to_netif_info())?;
            }
        }
        Ok(())
    }
}

impl NetChangeNotif for LanNetifs {
    async fn wait_changed(&self) {
        UnixNetifs.wait_changed().await;
    }
}

/// Minimal `EthDiag` implementation for Ethernet diagnostic cluster on endpoint 0.
struct DummyEthDiag;

impl EthDiag for DummyEthDiag {}

/// Spawn the live `rs-matter` Ethernet bridge on a dedicated OS thread with an
/// 8 MiB stack so `MatterStack` runs cleanly alongside Tokio without large-stack
/// pressure or `Send` constraints.
pub(crate) fn spawn_matter_stack(
    cfg: MatterBridgeConfig,
    state: Arc<RwLock<SharedBridgeState>>,
    status: Arc<AsyncRwLock<MatterBridgeStatus>>,
    cmd_tx: mpsc::Sender<MatterInboundCommand>,
    control_rx: mpsc::UnboundedReceiver<BridgeControl>,
) {
    let builder = std::thread::Builder::new()
        .name("domus-matter".to_string())
        .stack_size(8 * 1024 * 1024);

    if let Err(err) = builder.spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                warn!(error = %err, "failed to create tokio runtime for Matter bridge");
                return;
            }
        };
        rt.block_on(async move {
            let stack = run_matter_stack(cfg, state, status.clone(), cmd_tx, control_rx);
            if let Err(err) = with_stable_waker(stack).await {
                warn!(error = %err, "Matter bridge stack exited with error");
            }
            let mut st = status.write().await;
            st.listening = false;
            st.commissioning_open = false;
        });
    }) {
        warn!(error = %err, "failed to spawn Matter bridge thread");
    }
}

/// Forwards wakes to the most recent waker of the task polling
/// [`with_stable_waker`].
struct ForwardingWaker(Mutex<Option<Waker>>);

impl Wake for ForwardingWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        let guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(waker) = guard.as_ref() {
            waker.wake_by_ref();
        }
    }
}

/// Poll `fut` with one waker whose identity never changes.
///
/// `rs-matter` timers use the `embassy-time` std driver, whose fixed-size
/// queue deduplicates entries with [`Waker::will_wake`]. Tokio's `block_on`
/// waker fails `will_wake` against its own clones, so every poll adds a
/// duplicate timer entry; once the queue is full, each insert evicts and wakes
/// an older entry, which polls the stack again and spins it at full CPU.
///
/// Remove once a released tokio includes
/// <https://github.com/tokio-rs/tokio/pull/8819>.
async fn with_stable_waker<F: Future>(fut: F) -> F::Output {
    let forward = Arc::new(ForwardingWaker(Mutex::new(None)));
    let waker = Waker::from(Arc::clone(&forward));
    let mut fut = pin!(fut);
    poll_fn(move |cx| {
        {
            let mut current = forward.0.lock().unwrap_or_else(PoisonError::into_inner);
            if !current.as_ref().is_some_and(|w| w.will_wake(cx.waker())) {
                *current = Some(cx.waker().clone());
            }
        }
        fut.as_mut().poll(&mut Context::from_waker(&waker))
    })
    .await
}

async fn run_matter_stack(
    cfg: MatterBridgeConfig,
    state: Arc<RwLock<SharedBridgeState>>,
    status: Arc<AsyncRwLock<MatterBridgeStatus>>,
    cmd_tx: mpsc::Sender<MatterInboundCommand>,
    control_rx: mpsc::UnboundedReceiver<BridgeControl>,
) -> Result<()> {
    let mut password = Spake2pVerifierPassword::new();
    password
        .access_mut()
        .copy_from_slice(&cfg.passcode.to_le_bytes());
    let dev_comm = DevCommData::Passcode(BasicCommData {
        password,
        discriminator: cfg.discriminator,
    });

    let device_name = cfg.device_name.clone();
    let mut basic_info = BasicInfoConfig::new();
    basic_info.vid = cfg.vendor_id;
    basic_info.pid = cfg.product_id;
    basic_info.vendor_name = "domusd";
    basic_info.product_name = truncate_str(&device_name, 32);
    basic_info.product_label = truncate_str(&device_name, 64);
    basic_info.device_name = truncate_str(&device_name, 32);
    basic_info.device_type = Some(devices::DEV_TYPE_AGGREGATOR.dtype);
    basic_info.hw_ver = 1;
    basic_info.hw_ver_str = "1.0";
    basic_info.sw_ver = 1;
    basic_info.sw_ver_str = env!("CARGO_PKG_VERSION");
    basic_info.serial_no = "DOMUSD-01";

    let storage_dir: PathBuf = cfg
        .storage_dir
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join("domusd-matter"));
    std::fs::create_dir_all(&storage_dir)?;
    let mut store = DirKvBlobStore::new(storage_dir.clone());

    let stack = Box::new(
        MatterStack::<STACK_BUMP_SIZE, EthNetwork<'static>>::new_with_port(
            &basic_info,
            dev_comm,
            &TEST_DEV_ATT,
            cfg.port,
        ),
    );

    let rng = <rand::rngs::StdRng as rand::SeedableRng>::try_from_rng(&mut rand::rngs::SysRng)
        .map_err(|e| anyhow::anyhow!("failed to seed Matter OS RNG: {e}"))?;
    let crypto = default_crypto(rng, TEST_DAC_PRIVKEY);
    stack
        .startup(&crypto, &mut store)
        .await
        .map_err(|e| anyhow::anyhow!("Matter stack startup failed: {e:?}"))?;

    let lan_netifs = LanNetifs {
        preferred: cfg.interface.clone(),
    };
    let lan_summary = lan_netifs.summary();
    info!(
        port = cfg.port,
        storage = %storage_dir.display(),
        interface = lan_summary.as_deref().unwrap_or("default"),
        commissioned = stack.matter().has_fabrics(),
        "Matter bridge initialized"
    );

    let rand_for_root = crypto
        .weak_rand()
        .map_err(|e| anyhow::anyhow!("Matter weak_rand failed: {e:?}"))?;
    let root_handler = MatterStack::<STACK_BUMP_SIZE, EthNetwork<'static>>::root_handler(
        stack.matter(),
        &(),
        rand_for_root,
    );

    let metadata = BridgeMetadata {
        state: state.clone(),
    };

    let rand_for_dv = || crypto.weak_rand().expect("OS weak RNG is infallible");
    let agg_desc = DescHandler::new_aggregator(Dataver::new_rand(&mut rand_for_dv()));
    let ep_desc = DescHandler::new(Dataver::new_rand(&mut rand_for_dv()));
    let bridged_info = BridgedBasicInfoHandler::new(
        state.clone(),
        stack.matter(),
        status.clone(),
        control_rx,
        lan_summary,
    );
    let on_off_handler = BridgedOnOffHandler {
        state: state.clone(),
        cmd_tx: cmd_tx.clone(),
    };
    let level_handler = BridgedLevelControlHandler {
        state: state.clone(),
        cmd_tx: cmd_tx.clone(),
    };
    let color_handler = BridgedColorControlHandler {
        state: state.clone(),
        cmd_tx,
    };
    let contact_handler = BridgedBooleanStateHandler { state };

    let handler = EmptyHandler
        .chain(
            |ep, c| ep == 1 && c == DescHandler::CLUSTER.id,
            agg_desc.adapt(),
        )
        .chain(
            |ep, c| ep >= 2 && c == DescHandler::CLUSTER.id,
            ep_desc.adapt(),
        )
        .chain(
            |ep, c| ep >= 2 && c == BRIDGED_INFO_CLUSTER.id,
            bridged_device_basic_information::HandlerAdaptor(bridged_info),
        )
        .chain(
            |ep, c| ep >= 2 && c == ON_OFF_CLUSTER.id,
            on_off::HandlerAdaptor(on_off_handler),
        )
        .chain(
            |ep, c| ep >= 2 && c == LEVEL_CONTROL_CLUSTER.id,
            level_control::HandlerAdaptor(level_handler),
        )
        .chain(
            |ep, c| ep >= 2 && c == COLOR_CONTROL_CLUSTER.id,
            color_control::HandlerAdaptor(color_handler),
        )
        .chain(
            |ep, c| ep >= 2 && c == BOOLEAN_STATE_CLUSTER.id,
            boolean_state::HandlerAdaptor(contact_handler),
        );

    let full_handler = Async(root_handler.chain(|ep, _c| ep >= 1, handler));
    let data_model = (metadata, full_handler);

    let net_stack = StdNetStack::new();
    let ethernet =
        PreexistingEthernet::new(net_stack, lan_netifs, DummyEthDiag, BuiltinMdns::new());
    let kv = stack.kv(store);

    stack
        .run_eth(ethernet, &crypto, data_model, kv, ())
        .await
        .map_err(|e| anyhow::anyhow!("Matter stack run_eth failed: {e:?}"))?;

    Ok(())
}

/// Apply an observed `domusd` trait update into `SharedBridgeState` and return
/// the `(endpoint_id, cluster_id, attr_id)` notifications to emit to Matter subscribers.
pub(crate) fn apply_observation_to_state(
    state: &RwLock<SharedBridgeState>,
    entity_id: &str,
    value: &TraitValue,
    quality: ValueQuality,
) -> Vec<(EndptId, ClusterId, AttrId)> {
    let mut notifs = Vec::new();
    let mut guard = state
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(ep) = guard.by_entity_id_mut(entity_id) else {
        return notifs;
    };
    let ep_id = ep.endpoint_id;
    let reachable = quality != ValueQuality::Unavailable;
    let mut bumped_info = false;
    let mut bumped_on_off = false;
    let mut bumped_level = false;
    let mut bumped_color = false;
    let mut bumped_contact = false;
    if ep.reachable != reachable {
        ep.reachable = reachable;
        bumped_info = true;
        notifs.push((
            ep_id,
            BRIDGED_INFO_CLUSTER.id,
            bridged_device_basic_information::AttributeId::Reachable as _,
        ));
    }
    match value {
        TraitValue::Switchable { on } => {
            if ep.on != *on {
                ep.on = *on;
                bumped_on_off = true;
                notifs.push((ep_id, ON_OFF_CLUSTER.id, on_off::AttributeId::OnOff as _));
            }
        }
        TraitValue::Dimmable { brightness_pct } => {
            let level = pct_to_matter_level(*brightness_pct);
            if ep.level != level {
                ep.level = level;
                bumped_level = true;
                notifs.push((
                    ep_id,
                    LEVEL_CONTROL_CLUSTER.id,
                    level_control::AttributeId::CurrentLevel as _,
                ));
            }
        }
        TraitValue::ColorTemp { kelvin } => {
            let mireds = kelvin_to_mireds(*kelvin);
            if ep.color_temp_mireds != mireds {
                ep.color_temp_mireds = mireds;
                bumped_color = true;
                notifs.push((
                    ep_id,
                    COLOR_CONTROL_CLUSTER.id,
                    color_control::AttributeId::ColorTemperatureMireds as _,
                ));
            }
        }
        TraitValue::ContactSensor { open } if ep.contact_open != *open => {
            ep.contact_open = *open;
            bumped_contact = true;
            notifs.push((
                ep_id,
                BOOLEAN_STATE_CLUSTER.id,
                boolean_state::AttributeId::StateValue as _,
            ));
        }
        _ => {}
    }
    if bumped_info {
        guard.dataver_bridged_info = guard.dataver_bridged_info.wrapping_add(1);
    }
    if bumped_on_off {
        guard.dataver_on_off = guard.dataver_on_off.wrapping_add(1);
    }
    if bumped_level {
        guard.dataver_level = guard.dataver_level.wrapping_add(1);
    }
    if bumped_color {
        guard.dataver_color = guard.dataver_color.wrapping_add(1);
    }
    if bumped_contact {
        guard.dataver_contact = guard.dataver_contact.wrapping_add(1);
    }
    notifs
}

/// Update only the `Reachable` attribute for a bridged endpoint (used when a
/// driver reports quality without a trait payload, e.g. `ValueQuality::Unavailable`).
pub(crate) fn apply_reachability_to_state(
    state: &RwLock<SharedBridgeState>,
    entity_id: &str,
    quality: ValueQuality,
) -> Option<(EndptId, ClusterId, AttrId)> {
    let mut guard = state
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ep = guard.by_entity_id_mut(entity_id)?;
    let reachable = quality != ValueQuality::Unavailable;
    if ep.reachable == reachable {
        return None;
    }
    let ep_id = ep.endpoint_id;
    ep.reachable = reachable;
    guard.dataver_bridged_info = guard.dataver_bridged_info.wrapping_add(1);
    Some((
        ep_id,
        BRIDGED_INFO_CLUSTER.id,
        bridged_device_basic_information::AttributeId::Reachable as _,
    ))
}

#[cfg(test)]
mod stable_waker_tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::task::Poll;

    use rs_matter::utils::timers::{Duration, Instant, Timer};

    use super::*;

    /// A few spurious wakes must not snowball through the `embassy-time`
    /// queue into a busy loop (see [`with_stable_waker`]). The tokio waker only
    /// fails `will_wake` in optimized builds, so this guards the fix under
    /// `cargo test --release`.
    #[test]
    fn embassy_timers_stay_idle_under_tokio_block_on() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let polls = AtomicU32::new(0);
        rt.block_on(with_stable_waker(async {
            let mut parked = pin!(Timer::at(Instant::MAX));
            let mut done = pin!(Timer::after(Duration::from_millis(300)));
            let mut kicks = 100;
            poll_fn(|cx| {
                polls.fetch_add(1, Ordering::Relaxed);
                let _ = parked.as_mut().poll(cx);
                if done.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(());
                }
                if kicks > 0 {
                    kicks -= 1;
                    cx.waker().wake_by_ref();
                }
                Poll::Pending
            })
            .await;
        }));
        let polls = polls.load(Ordering::Relaxed);
        assert!(
            polls < 1_000,
            "timer queue amplified 100 wakes into {polls} polls"
        );
    }
}
