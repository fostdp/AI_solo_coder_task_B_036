use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LightningStrike {
    #[schema(example = "LIGHTNING-2026-001")]
    pub strike_id: String,
    #[schema(example = "WT001")]
    pub turbine_id: String,
    #[schema(example = 116.455)]
    pub longitude: f64,
    #[schema(example = 39.904)]
    pub latitude: f64,
    #[schema(example = 45.2)]
    pub distance_to_turbine: f64,
    #[schema(example = -65.8)]
    pub current_amplitude_ka: f64,
    #[schema(example = "negative")]
    pub polarity: String,
    #[schema(example = 8.5)]
    pub rise_time_us: f64,
    #[schema(example = 45.2)]
    pub stroke_multiplicity: u32,
    #[serde(default = "Utc::now")]
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LightningDamageAssessment {
    #[schema(example = "LIGHTNING-2026-001")]
    pub strike_id: String,
    #[schema(example = "WT001")]
    pub turbine_id: String,
    #[schema(example = "A")]
    pub blade_id: String,
    #[schema(example = 0.75)]
    pub damage_probability: f64,
    #[schema(example = 3)]
    pub severity_level: u8,
    #[schema(example = "moderate")]
    pub severity: String,
    #[schema(example = "mid")]
    pub attachment_section: String,
    #[schema(example = 12.5)]
    pub attachment_position: f64,
    #[schema(example = 98.5)]
    pub ae_peak_amplitude: f64,
    #[schema(example = 2500.0)]
    pub ae_energy: f64,
    pub damage_indicators: Vec<DamageIndicator>,
    pub recommended_action: String,
    #[serde(default = "Utc::now")]
    pub assessment_time: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DamageIndicator {
    pub indicator_type: String,
    pub value: f64,
    pub threshold: f64,
    pub exceeded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightningLocationSystem {
    pub system_id: String,
    pub provider: String,
    pub accuracy_meters: f64,
    pub detection_threshold_ka: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AEMutationSignal {
    pub turbine_id: String,
    pub blade_id: String,
    pub pre_strike_features: AEFeatures,
    pub post_strike_features: AEFeatures,
    pub mutation_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AEFeatures {
    pub amplitude: f64,
    pub energy: f64,
    pub frequency_peak: f64,
    pub counts: f64,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LightningAttachmentPoint {
    pub turbine_id: String,
    pub blade_id: String,
    pub section: String,
    pub position_x: f64,
    pub position_y: f64,
    pub position_z: f64,
    pub probability: f64,
    pub severity_level: u8,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightningStrikeRecord {
    pub strike_id: String,
    pub timestamp: DateTime<Utc>,
    pub latitude: f64,
    pub longitude: f64,
    pub current_amplitude: f64,
    pub peak_current: f64,
    pub rise_time: f64,
    pub duration: f64,
    pub energy: f64,
    pub distance_to_turbine: f64,
    pub bearing: f64,
    pub detection_system: String,
    pub lightning_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AEMutationRecord {
    pub turbine_id: String,
    pub blade_id: String,
    pub sensor_id: String,
    pub timestamp: DateTime<Utc>,
    pub amplitude: f64,
    pub duration: f64,
    pub frequency_peak: f64,
    pub energy: f64,
    pub mutation_factor: f64,
    pub is_lightning_induced: bool,
}
