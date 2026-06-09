use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LightningConfig {
    pub detection_radius_km: f64,
    pub critical_current_ka: f64,
    pub warning_current_ka: f64,
    pub ae_monitoring_window_minutes: i64,
    pub ae_amplitude_threshold_db: f64,
    pub ae_energy_threshold: f64,
    pub ae_mutation_ratio: f64,
    pub maximum_strike_distance_km: f64,
    pub cooldown_minutes: i64,
    pub event_separation_seconds: i64,
    pub max_concurrent_strikes: usize,
    pub ae_signal_separation_threshold_db: f64,
    pub strike_cluster_radius_km: f64,
    pub strike_cluster_time_minutes: i64,
}

impl Default for LightningConfig {
    fn default() -> Self {
        Self {
            detection_radius_km: 10.0,
            critical_current_ka: 100.0,
            warning_current_ka: 50.0,
            ae_monitoring_window_minutes: 30,
            ae_amplitude_threshold_db: 90.0,
            ae_energy_threshold: 10000.0,
            ae_mutation_ratio: 3.0,
            maximum_strike_distance_km: 5.0,
            cooldown_minutes: 60,
            event_separation_seconds: 500,
            max_concurrent_strikes: 5,
            ae_signal_separation_threshold_db: 10.0,
            strike_cluster_radius_km: 2.0,
            strike_cluster_time_minutes: 10,
        }
    }
}

impl LightningConfig {
    pub fn from_toml_str(s: &str) -> Result<Self, String> {
        let parsed = toml::from_str::<toml::Value>(s)
            .map_err(|e| format!("解析TOML失败: {}", e))?;
        
        let mut cfg = Self::default();
        
        if let Some(lightning) = parsed.get("lightning") {
            if let Some(v) = lightning.get("detection_radius_km").and_then(|v| v.as_float()) {
                cfg.detection_radius_km = v;
            }
            if let Some(v) = lightning.get("critical_current_ka").and_then(|v| v.as_float()) {
                cfg.critical_current_ka = v;
            }
            if let Some(v) = lightning.get("warning_current_ka").and_then(|v| v.as_float()) {
                cfg.warning_current_ka = v;
            }
            if let Some(v) = lightning.get("event_separation_seconds").and_then(|v| v.as_integer()) {
                cfg.event_separation_seconds = v as i64;
            }
            if let Some(v) = lightning.get("max_concurrent_strikes").and_then(|v| v.as_integer()) {
                cfg.max_concurrent_strikes = v as usize;
            }
        }
        
        Ok(cfg)
    }
}
