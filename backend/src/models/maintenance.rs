use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MaintenancePriority {
    #[schema(example = 1)]
    pub rank: u32,
    #[schema(example = "WT001")]
    pub turbine_id: String,
    #[schema(example = "A")]
    pub blade_id: String,
    #[schema(example = 0.85)]
    pub priority_score: f64,
    #[schema(example = "critical")]
    pub priority_level: String,
    pub damage_type: String,
    pub severity_level: u8,
    pub fatigue_damage: f64,
    pub remaining_life_hours: f64,
    pub accessibility_score: f64,
    pub recommended_action: String,
    pub spare_parts: Vec<SparePart>,
    pub estimated_downtime_hours: f64,
    pub estimated_cost: f64,
    pub sail_windows: Vec<SailWindow>,
    pub parts_availability_score: Option<f64>,
    pub stale_inventory_parts: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SparePart {
    #[schema(example = "BLD-REP-001")]
    pub part_number: String,
    #[schema(example = "Composite repair kit - 5kg")]
    pub description: String,
    #[schema(example = 1)]
    pub quantity: u32,
    #[schema(example = 2500.0)]
    pub unit_price: f64,
    #[schema(example = "in_stock")]
    pub availability: String,
    pub lead_time_days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SailWindow {
    pub start_time: DateTime<Utc>,
    pub end_time: DateTime<Utc>,
    #[schema(example = 0.85)]
    pub suitability_score: f64,
    pub max_wind_speed: f64,
    pub wave_height: f64,
    pub visibility: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MaintenanceDecision {
    pub decision_id: String,
    pub method: String,
    pub criteria_weights: Vec<CriterionWeight>,
    pub priorities: Vec<MaintenancePriority>,
    #[serde(default = "Utc::now")]
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CriterionWeight {
    pub criterion: String,
    pub weight: f64,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AHPCriteria {
    pub severity_weight: f64,
    pub fatigue_weight: f64,
    pub accessibility_weight: f64,
    pub cost_weight: f64,
    pub urgency_weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BladeMaintenanceInfo {
    pub turbine_id: String,
    pub blade_id: String,
    pub damage_type: String,
    pub severity_level: u8,
    pub health_score: i32,
    pub cumulative_damage: f64,
    pub remaining_life_hours: f64,
    pub wind_farm_accessibility: WindFarmAccessibility,
    pub last_inspection: Option<DateTime<Utc>>,
    pub inspection_history: Vec<InspectionRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindFarmAccessibility {
    pub farm_id: String,
    pub current_accessibility_score: f64,
    pub average_accessibility: f64,
    pub weather_forecast: Vec<WeatherForecast>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeatherForecast {
    pub timestamp: DateTime<Utc>,
    pub wind_speed: f64,
    pub wave_height: f64,
    pub visibility: f64,
    pub precipitation: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InspectionRecord {
    pub timestamp: DateTime<Utc>,
    pub inspector: String,
    pub findings: String,
    pub recommendations: String,
    pub photos: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TOPSISResult {
    pub alternative_id: String,
    pub closeness_coefficient: f64,
    pub rank: u32,
    pub positive_distance: f64,
    pub negative_distance: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaintenancePlan {
    pub plan_id: String,
    pub time_horizon_days: u32,
    pub scheduled_maintenance: Vec<ScheduledMaintenance>,
    pub total_cost_estimate: f64,
    pub total_downtime_estimate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ScheduledMaintenance {
    pub maintenance_id: String,
    pub turbine_id: String,
    pub blade_id: String,
    pub scheduled_start: DateTime<Utc>,
    pub scheduled_end: DateTime<Utc>,
    pub maintenance_type: String,
    pub priority_level: String,
    pub crew_required: u32,
    pub required_parts: Vec<SparePart>,
    pub status: String,
}
