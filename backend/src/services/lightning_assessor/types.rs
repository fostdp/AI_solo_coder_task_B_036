use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use crate::models::lightning::{LightningStrike, LightningDamageAssessment, LightningAttachmentPoint};
use crate::models::ae::AEEvent;

#[derive(Clone, Debug)]
pub struct LightningAssessmentRecord {
    pub strike_id: String,
    pub assessment: LightningDamageAssessment,
    pub assessed_at: DateTime<Utc>,
    pub attachment_points: Vec<LightningAttachmentPoint>,
    pub event_cluster_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StrikeCluster {
    pub cluster_id: String,
    pub strikes: Vec<LightningStrike>,
    pub start_time: DateTime<Utc>,
    pub end_time: DateTime<Utc>,
}

#[derive(Clone, Debug)]
pub struct SeparatedAESignal {
    pub strike_id: String,
    pub ae_events: Vec<AEEvent>,
    pub signal_strength: f64,
    pub peak_time: DateTime<Utc>,
}

#[derive(Debug)]
pub enum LightningEventMessage {
    IngestStrike {
        strike: LightningStrike,
        ae_events: Vec<AEEvent>,
        respond_to: Option<tokio::sync::oneshot::Sender<Option<LightningDamageAssessment>>>,
    },
    ProcessCluster {
        cluster: StrikeCluster,
        ae_events: Vec<AEEvent>,
    },
    GetAssessment {
        strike_id: String,
        respond_to: tokio::sync::oneshot::Sender<Option<LightningAssessmentRecord>>,
    },
    Shutdown,
}
