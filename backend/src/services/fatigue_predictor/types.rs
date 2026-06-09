use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use crate::models::fatigue::DamagePoint;

#[derive(Clone, Debug)]
pub struct CumulativeDamageRecord {
    pub cumulative_damage: f64,
    pub last_updated: DateTime<Utc>,
    pub cycles_counted: u64,
    pub history: Vec<DamagePoint>,
    pub last_strain_value: f64,
    pub last_timestamp: Option<DateTime<Utc>>,
    pub data_gap_count: u64,
    pub outlier_count: u64,
    pub interpolated_count: u64,
}

impl Default for CumulativeDamageRecord {
    fn default() -> Self {
        Self {
            cumulative_damage: 0.0,
            last_updated: Utc::now(),
            cycles_counted: 0,
            history: Vec::new(),
            last_strain_value: 0.0,
            last_timestamp: None,
            data_gap_count: 0,
            outlier_count: 0,
            interpolated_count: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DataQualityReport {
    pub total_points: usize,
    pub valid_points: usize,
    pub outlier_removed: usize,
    pub gaps_detected: usize,
    pub interpolated_points: usize,
    pub max_gap_seconds: i64,
    pub avg_sampling_interval_seconds: f64,
}

impl Default for DataQualityReport {
    fn default() -> Self {
        Self {
            total_points: 0,
            valid_points: 0,
            outlier_removed: 0,
            gaps_detected: 0,
            interpolated_points: 0,
            max_gap_seconds: 0,
            avg_sampling_interval_seconds: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MinerInput {
    pub strain_amplitudes: Vec<f64>,
    pub cycle_counts: Vec<u64>,
    pub section: String,
    pub temperature: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MaterialSNCurve {
    pub material_name: String,
    pub stress_ratio: f64,
    pub a_coefficient: f64,
    pub b_coefficient: f64,
    pub fatigue_limit: f64,
    pub reference_temperature: f64,
}

impl Default for MaterialSNCurve {
    fn default() -> Self {
        Self {
            material_name: "Glass Fiber Reinforced Polymer (GFRP)".to_string(),
            stress_ratio: 0.1,
            a_coefficient: 1.0e15,
            b_coefficient: 12.5,
            fatigue_limit: 15.0,
            reference_temperature: 20.0,
        }
    }
}
