use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LoadReductionSimulation {
    #[schema(example = "WT001")]
    pub turbine_id: String,
    #[schema(example = "A")]
    pub blade_id: String,
    pub simulation_id: String,
    pub before_reduction: LoadState,
    pub after_reduction: LoadState,
    pub control_strategy: ControlStrategy,
    pub fatigue_life_gain: FatigueLifeGain,
    #[serde(default = "Utc::now")]
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LoadState {
    #[schema(example = "root")]
    pub section: String,
    #[schema(example = 45.2)]
    pub max_strain_amplitude: f64,
    #[schema(example = 850.5)]
    pub root_bending_moment: f64,
    #[schema(example = 120.3)]
    pub torsional_moment: f64,
    #[schema(example = 45.2)]
    pub load_distribution: Vec<LoadPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LoadPoint {
    pub position: f64,
    pub strain: f64,
    pub moment: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ControlStrategy {
    pub control_type: String,
    pub mpc_prediction_horizon: u32,
    pub mpc_control_horizon: u32,
    pub blade_pitch_angles: Vec<f64>,
    pub pitch_rate_limit: f64,
    pub optimization_objective: String,
    pub constraints: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FatigueLifeGain {
    #[schema(example = 28.5)]
    pub load_reduction_percentage: f64,
    #[schema(example = 35.2)]
    pub life_extension_percentage: f64,
    #[schema(example = 4500)]
    pub additional_life_hours: f64,
    #[schema(example = 0.51)]
    pub additional_life_years: f64,
    #[schema(example = 0.0085)]
    pub damage_rate_reduction: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MPCState {
    pub turbine_id: String,
    pub wind_speed: f64,
    pub wind_direction: f64,
    pub rotor_speed: f64,
    pub generator_torque: f64,
    pub blade_pitch_angles: [f64; 3],
    pub strain_measurements: Vec<f64>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MPCOutput {
    pub optimal_pitch_angles: [f64; 3],
    pub predicted_load_reduction: f64,
    pub predicted_bending_moments: [f64; 3],
    pub constraint_violations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LoadComparison {
    pub turbine_id: String,
    pub blade_id: String,
    pub section: String,
    pub before_strain: Vec<f64>,
    pub after_strain: Vec<f64>,
    pub time_points: Vec<DateTime<Utc>>,
    pub reduction_stats: ReductionStats,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReductionStats {
    pub mean_reduction: f64,
    pub max_reduction: f64,
    pub min_reduction: f64,
    pub std_reduction: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LoadReductionTelemetry {
    #[schema(example = "WT001")]
    pub turbine_id: String,
    #[serde(default = "Utc::now")]
    pub timestamp: DateTime<Utc>,
    #[schema(example = 12.5)]
    pub wind_speed: f64,
    #[schema(example = 180.0)]
    pub wind_direction: f64,
    #[schema(example = 8500.0)]
    pub baseline_load_root: f64,
    #[schema(example = 6200.0)]
    pub baseline_load_mid: f64,
    #[schema(example = 3100.0)]
    pub baseline_load_tip: f64,
    #[schema(example = 6200.0)]
    pub optimized_load_root: f64,
    #[schema(example = 4500.0)]
    pub optimized_load_mid: f64,
    #[schema(example = 2300.0)]
    pub optimized_load_tip: f64,
    #[schema(example = 5.2)]
    pub pitch_angle_a: f64,
    #[schema(example = 4.8)]
    pub pitch_angle_b: f64,
    #[schema(example = 5.5)]
    pub pitch_angle_c: f64,
    #[schema(example = 20)]
    pub mpc_prediction_horizon: u32,
    #[schema(example = 5)]
    pub mpc_control_horizon: u32,
    #[schema(example = 28.5)]
    pub fatigue_gain_percent: f64,
}
