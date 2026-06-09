use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FatigueLifePrediction {
    #[schema(example = "WT001")]
    pub turbine_id: String,
    #[schema(example = "A")]
    pub blade_id: String,
    #[schema(example = "root")]
    pub section: String,
    #[schema(example = 0.65)]
    pub cumulative_damage: f64,
    #[schema(example = 24500)]
    pub remaining_life_hours: f64,
    #[schema(example = 2.8)]
    pub remaining_life_years: f64,
    #[schema(example = 1800)]
    pub cycles_analyzed: u64,
    #[schema(example = "normal")]
    pub fatigue_level: String,
    #[schema(example = 45.2)]
    pub max_strain_amplitude: f64,
    #[schema(example = 12.5)]
    pub mean_stress_correction_factor: f64,
    #[serde(default = "Utc::now")]
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FatigueLifeHistory {
    pub turbine_id: String,
    pub blade_id: String,
    pub section: String,
    pub cumulative_damage_history: Vec<DamagePoint>,
    pub prediction: FatigueLifePrediction,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DamagePoint {
    pub timestamp: DateTime<Utc>,
    pub cumulative_damage: f64,
    pub strain_amplitude: f64,
    pub cycle_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaterialSNCurve {
    pub material_name: String,
    pub stress_ratio: f64,
    pub a_coefficient: f64,
    pub b_coefficient: f64,
    pub fatigue_limit: f64,
    pub reference_temperature: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinerDamageInput {
    pub strain_amplitudes: Vec<f64>,
    pub cycle_counts: Vec<u64>,
    pub section: String,
    pub temperature: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FatigueThreshold {
    pub warning: f64,
    pub critical: f64,
}
