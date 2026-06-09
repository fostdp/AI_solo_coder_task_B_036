use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FatigueConfig {
    pub warning_threshold: f64,
    pub critical_threshold: f64,
    pub design_life_hours: f64,
    pub stress_concentration_factor: f64,
    pub temperature_correction_factor: f64,
    pub rainflow_cycle_count_window_hours: i64,
    pub damage_history_days: i64,
    pub max_data_gap_seconds: i64,
    pub outlier_sigma_threshold: f64,
    pub max_strain_value: f64,
    pub min_strain_value: f64,
    pub max_interpolation_gap_seconds: i64,
}

impl Default for FatigueConfig {
    fn default() -> Self {
        Self {
            warning_threshold: 0.6,
            critical_threshold: 0.8,
            design_life_hours: 120000.0,
            stress_concentration_factor: 2.5,
            temperature_correction_factor: 0.005,
            rainflow_cycle_count_window_hours: 24,
            damage_history_days: 30,
            max_data_gap_seconds: 300,
            outlier_sigma_threshold: 3.0,
            max_strain_value: 2000.0,
            min_strain_value: -2000.0,
            max_interpolation_gap_seconds: 3600,
        }
    }
}

impl FatigueConfig {
    pub fn from_toml_str(s: &str) -> Result<Self, String> {
        let parsed = toml::from_str::<toml::Value>(s)
            .map_err(|e| format!("解析TOML失败: {}", e))?;
        
        let mut cfg = Self::default();
        
        if let Some(fatigue) = parsed.get("fatigue") {
            if let Some(v) = fatigue.get("warning_threshold").and_then(|v| v.as_float()) {
                cfg.warning_threshold = v;
            }
            if let Some(v) = fatigue.get("critical_threshold").and_then(|v| v.as_float()) {
                cfg.critical_threshold = v;
            }
            if let Some(v) = fatigue.get("design_life_hours").and_then(|v| v.as_float()) {
                cfg.design_life_hours = v;
            }
            if let Some(v) = fatigue.get("stress_concentration_factor").and_then(|v| v.as_float()) {
                cfg.stress_concentration_factor = v;
            }
            if let Some(v) = fatigue.get("rainflow_cycle_count_window_hours").and_then(|v| v.as_integer()) {
                cfg.rainflow_cycle_count_window_hours = v as i64;
            }
            if let Some(v) = fatigue.get("damage_history_days").and_then(|v| v.as_integer()) {
                cfg.damage_history_days = v as i64;
            }
        }
        
        Ok(cfg)
    }
}
