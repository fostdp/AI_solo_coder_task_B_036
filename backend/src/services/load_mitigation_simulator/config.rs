use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoadReductionConfig {
    pub mpc_prediction_horizon: u32,
    pub mpc_control_horizon: u32,
    pub sampling_interval_seconds: u32,
    pub max_pitch_angle_deg: f64,
    pub min_pitch_angle_deg: f64,
    pub max_pitch_rate_deg_per_sec: f64,
    pub load_reduction_target: f64,
    pub rotor_speed_rated_rpm: f64,
    pub wind_speed_rated: f64,
    pub blade_number: u32,
    pub fatigue_damage_rate_smoothing_window: u32,
    pub simulation_window_minutes: i64,
    pub turbulence_intensity_threshold: f64,
    pub robust_control_gain: f64,
    pub constraint_softening_weight: f64,
    pub control_smoothing_factor: f64,
    pub wind_speed_filter_alpha: f64,
    pub strain_filter_alpha: f64,
    pub maximum_constraint_violation_deg: f64,
    pub maximum_pitch_delta_deg: f64,
}

impl Default for LoadReductionConfig {
    fn default() -> Self {
        Self {
            mpc_prediction_horizon: 20,
            mpc_control_horizon: 5,
            sampling_interval_seconds: 1,
            max_pitch_angle_deg: 30.0,
            min_pitch_angle_deg: -5.0,
            max_pitch_rate_deg_per_sec: 8.0,
            load_reduction_target: 0.25,
            rotor_speed_rated_rpm: 12.0,
            wind_speed_rated: 12.0,
            blade_number: 3,
            fatigue_damage_rate_smoothing_window: 10,
            simulation_window_minutes: 60,
            turbulence_intensity_threshold: 0.18,
            robust_control_gain: 0.5,
            constraint_softening_weight: 100.0,
            control_smoothing_factor: 0.3,
            wind_speed_filter_alpha: 0.15,
            strain_filter_alpha: 0.1,
            maximum_constraint_violation_deg: 2.0,
            maximum_pitch_delta_deg: 15.0,
        }
    }
}

impl LoadReductionConfig {
    pub fn from_toml_str(s: &str) -> Result<Self, String> {
        let parsed = toml::from_str::<toml::Value>(s)
            .map_err(|e| format!("解析TOML失败: {}", e))?;
        
        let mut cfg = Self::default();
        
        if let Some(mpc) = parsed.get("load_reduction") {
            if let Some(v) = mpc.get("mpc_prediction_horizon").and_then(|v| v.as_integer()) {
                cfg.mpc_prediction_horizon = v as u32;
            }
            if let Some(v) = mpc.get("mpc_control_horizon").and_then(|v| v.as_integer()) {
                cfg.mpc_control_horizon = v as u32;
            }
            if let Some(v) = mpc.get("turbulence_intensity_threshold").and_then(|v| v.as_float()) {
                cfg.turbulence_intensity_threshold = v;
            }
            if let Some(v) = mpc.get("robust_control_gain").and_then(|v| v.as_float()) {
                cfg.robust_control_gain = v;
            }
        }
        
        Ok(cfg)
    }
}
