use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MaintenanceConfig {
    pub decision_method: String,
    pub max_priority_blades: usize,
    pub sail_window_horizon_days: i64,
    pub min_accessibility_score: f64,
    pub max_wind_speed_for_sail: f64,
    pub max_wave_height_for_sail: f64,
    pub min_visibility_km: f64,
    pub max_precipitation_mm: f64,
    pub default_crew_size: u32,
    pub time_horizon_days: u32,
    pub cost_priority_weight: f64,
    pub inventory_sync_interval_minutes: i64,
    pub inventory_staleness_threshold_minutes: i64,
    pub parts_availability_weight: f64,
    pub safety_stock_level: f64,
    pub max_stale_data_allowed_minutes: i64,
    pub inventory_adjustment_factor: f64,
}

impl Default for MaintenanceConfig {
    fn default() -> Self {
        Self {
            decision_method: "TOPSIS".to_string(),
            max_priority_blades: 20,
            sail_window_horizon_days: 14,
            min_accessibility_score: 0.3,
            max_wind_speed_for_sail: 12.0,
            max_wave_height_for_sail: 2.5,
            min_visibility_km: 5.0,
            max_precipitation_mm: 1.0,
            default_crew_size: 3,
            time_horizon_days: 30,
            cost_priority_weight: 0.3,
            inventory_sync_interval_minutes: 30,
            inventory_staleness_threshold_minutes: 60,
            parts_availability_weight: 0.15,
            safety_stock_level: 0.2,
            max_stale_data_allowed_minutes: 180,
            inventory_adjustment_factor: 0.3,
        }
    }
}

impl MaintenanceConfig {
    pub fn from_toml_str(s: &str) -> Result<Self, String> {
        let parsed = toml::from_str::<toml::Value>(s)
            .map_err(|e| format!("解析TOML失败: {}", e))?;
        
        let mut cfg = Self::default();
        
        if let Some(maintenance) = parsed.get("maintenance") {
            if let Some(v) = maintenance.get("decision_method").and_then(|v| v.as_str()) {
                cfg.decision_method = v.to_string();
            }
            if let Some(v) = maintenance.get("inventory_sync_interval_minutes").and_then(|v| v.as_integer()) {
                cfg.inventory_sync_interval_minutes = v as i64;
            }
            if let Some(v) = maintenance.get("parts_availability_weight").and_then(|v| v.as_float()) {
                cfg.parts_availability_weight = v;
            }
        }
        
        Ok(cfg)
    }
}
