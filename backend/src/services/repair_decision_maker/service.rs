use std::collections::HashMap;
use std::sync::Arc;
use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;
use tracing::{info, warn, debug};
use uuid::Uuid;
use crate::models::maintenance::{
    MaintenancePriority, MaintenanceDecision, CriterionWeight,
    BladeMaintenanceInfo, WindFarmAccessibility, WeatherForecast,
    SailWindow, SparePart, AHPCriteria, TOPSISResult,
    MaintenancePlan, ScheduledMaintenance, InspectionRecord,
};
use crate::models::damage::{DamageType, DamageFeatures};
use crate::models::blade::BladeHealth;
use crate::services::influxdb_service::InfluxDBService;
use super::config::MaintenanceConfig;
use super::inventory_sync::InventorySyncService;
use super::types::{InventoryState, InventorySyncMessage};
use crate::services::fatigue_predictor::FatiguePredictor;
use crate::services::lightning_assessor::LightningAssessor;

pub struct RepairDecisionMaker {
    config: Arc<MaintenanceConfig>,
    influxdb: Arc<InfluxDBService>,
    fatigue_predictor: Arc<FatiguePredictor>,
    lightning_assessor: Arc<LightningAssessor>,
    inventory_service: Arc<InventorySyncService>,
    decision_history: Arc<Mutex<HashMap<String, MaintenanceDecision>>>,
    plan_history: Arc<Mutex<HashMap<String, MaintenancePlan>>>,
    ahp_criteria: AHPCriteria,
    spare_parts_database: Arc<Mutex<HashMap<String, SparePart>>>,
    inventory_sync_sender: tokio::sync::mpsc::Sender<InventorySyncMessage>,
    last_inventory_sync: Arc<Mutex<DateTime<Utc>>>,
}

impl RepairDecisionMaker {
    pub fn new(
        config: MaintenanceConfig,
        influxdb: Arc<InfluxDBService>,
        fatigue_predictor: Arc<FatiguePredictor>,
        lightning_assessor: Arc<LightningAssessor>,
        inventory_service: Arc<InventorySyncService>,
        inventory_sync_sender: tokio::sync::mpsc::Sender<InventorySyncMessage>,
    ) -> Self {
        let ahp_criteria = AHPCriteria {
            severity_weight: 0.30,
            fatigue_weight: 0.25,
            accessibility_weight: 0.20,
            cost_weight: 0.15,
            risk_weight: 0.10,
        };

        Self {
            config: Arc::new(config),
            influxdb,
            fatigue_predictor,
            lightning_assessor,
            inventory_service,
            decision_history: Arc::new(Mutex::new(HashMap::new())),
            plan_history: Arc::new(Mutex::new(HashMap::new())),
            ahp_criteria,
            spare_parts_database: Arc::new(Mutex::new(Self::initialize_spare_parts())),
            inventory_sync_sender,
            last_inventory_sync: Arc::new(Mutex::new(Utc::now())),
        }
    }

    fn initialize_spare_parts() -> HashMap<String, SparePart> {
        let mut db = HashMap::new();
        
        let parts = vec![
            SparePart {
                part_number: "BLD-SEN-001".to_string(),
                description: "应变传感器".to_string(),
                unit_price: 1500.0,
                lead_time_days: 7,
                quantity_required: 4,
            },
            SparePart {
                part_number: "BLD-REP-002".to_string(),
                description: "复合材料修复套件".to_string(),
                unit_price: 8000.0,
                lead_time_days: 14,
                quantity_required: 2,
            },
            SparePart {
                part_number: "BLD-ADH-003".to_string(),
                description: "结构胶粘剂".to_string(),
                unit_price: 500.0,
                lead_time_days: 3,
                quantity_required: 10,
            },
        ];

        for part in parts {
            db.insert(part.part_number.clone(), part);
        }

        db
    }

    pub async fn sync_inventory_state(&self) -> Result<(), String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        
        self.inventory_sync_sender.send(InventorySyncMessage::SyncNow {
            respond_to: Some(tx),
        }).await.map_err(|e| format!("发送同步请求失败: {}", e))?;

        rx.await.map_err(|e| format!("等待同步响应失败: {}", e))?
    }

    pub fn check_inventory_staleness(&self) -> Vec<String> {
        let inventory = self.inventory_service.get_inventory_state();
        let inventory = inventory.try_lock().unwrap_or_default();
        
        let now = Utc::now();
        let threshold = Duration::minutes(self.config.inventory_staleness_threshold_minutes);
        
        inventory.iter()
            .filter(|(_, state)| {
                let age = now - state.last_updated;
                age > threshold
            })
            .map(|(part_num, _)| part_num.clone())
            .collect()
    }

    pub fn calculate_parts_availability_score(&self, parts: &[SparePart]) -> f64 {
        self.inventory_service.calculate_availability_score(parts)
    }

    pub fn adjust_priority_for_inventory(
        &self,
        blade: &BladeMaintenanceInfo,
        priority_score: f64,
    ) -> (f64, f64, Vec<String>) {
        let required_parts = self.get_required_parts(blade);
        let availability_score = self.calculate_parts_availability_score(&required_parts);
        
        let stale_parts = self.check_inventory_staleness();
        
        let adjustment = if availability_score < 0.3 {
            -self.config.inventory_adjustment_factor
        } else if availability_score < 0.6 {
            -self.config.inventory_adjustment_factor * 0.5
        } else if availability_score < 0.8 {
            -self.config.inventory_adjustment_factor * 0.2
        } else {
            0.0
        };

        let stale_adjustment = if !stale_parts.is_empty() {
            -self.config.inventory_adjustment_factor * 0.3
        } else {
            0.0
        };

        let adjusted_score = (priority_score + adjustment + stale_adjustment).max(0.0);
        let total_adjustment = adjustment + stale_adjustment;

        (adjusted_score, availability_score, stale_parts)
    }

    fn get_required_parts(&self, blade: &BladeMaintenanceInfo) -> Vec<SparePart> {
        let db = self.spare_parts_database.lock();
        let mut parts = Vec::new();

        for damage in &blade.damage_types {
            match damage {
                DamageType::MatrixCracking => {
                    if let Some(part) = db.get("BLD-ADH-003") {
                        parts.push(part.clone());
                    }
                }
                DamageType::FiberBreakage => {
                    if let Some(part) = db.get("BLD-REP-002") {
                        parts.push(part.clone());
                    }
                }
                DamageType::Delamination => {
                    if let Some(part) = db.get("BLD-REP-002") {
                        parts.push(part.clone());
                    }
                }
                _ => {}
            }

            if let Some(part) = db.get("BLD-SEN-001") {
                parts.push(part.clone());
            }
        }

        parts
    }

    pub fn get_inventory_projection(&self, part_number: &str, days: i64) -> super::types::InventoryProjection {
        self.inventory_service.get_inventory_projection(part_number, days)
    }

    pub async fn force_inventory_sync(&self) -> Result<(), String> {
        self.sync_inventory_state().await
    }

    pub fn get_inventory_status(&self) -> HashMap<String, InventoryState> {
        let inventory = self.inventory_service.get_inventory_state();
        inventory.try_lock().unwrap_or_default().clone()
    }

    pub async fn generate_maintenance_priorities(
        &self,
        method: Option<&str>,
    ) -> MaintenanceDecision {
        debug!("开始生成维修优先级，方法: {:?}", method);

        if let Err(e) = self.sync_inventory_state().await {
            warn!("库存同步失败，将使用缓存数据: {}", e);
        }

        let blades = self.collect_blade_maintenance_info().await;
        let method = method.unwrap_or(&self.config.decision_method);

        let mut priorities: Vec<MaintenancePriority> = blades.iter()
            .map(|blade| self.calculate_blade_priority(blade, method))
            .collect();

        priorities.sort_by(|a, b| b.priority_score.partial_cmp(&a.priority_score).unwrap_or(std::cmp::Ordering::Equal));
        priorities.truncate(self.config.max_priority_blades);

        let accessibility = self.get_wind_farm_accessibility();
        let sail_windows = self.predict_sail_windows(&accessibility);

        let decision = MaintenanceDecision {
            decision_id: format!("DEC-{}", Uuid::new_v4()),
            method: method.to_string(),
            priorities: priorities.clone(),
            accessibility,
            sail_windows,
            criteria_weights: CriterionWeight {
                severity: self.ahp_criteria.severity_weight,
                fatigue: self.ahp_criteria.fatigue_weight,
                accessibility: self.ahp_criteria.accessibility_weight,
                cost: self.ahp_criteria.cost_weight,
                risk: self.ahp_criteria.risk_weight,
                parts_availability: self.config.parts_availability_weight,
            },
            generated_at: Utc::now(),
        };

        let key = format!("{}", Utc::now().date_naive());
        self.decision_history.lock().insert(key, decision.clone());

        decision
    }

    async fn collect_blade_maintenance_info(&self) -> Vec<BladeMaintenanceInfo> {
        let mut blades = Vec::new();
        let turbines = 5;

        for t in 1..=turbines {
            let turbine_id = format!("WT{:03}", t);
            for blade_id in ["A", "B", "C"] {
                let fatigue = self.fatigue_predictor.predict_blade_life(&turbine_id, blade_id, "root").await;
                let damage_types = self.simulate_damage_types(t, blade_id);
                
                let (health_score, severity) = if let Some(f) = &fatigue {
                    (1.0 - f.cumulative_damage, f.fatigue_level.clone())
                } else {
                    (0.7 + rand::random::<f64>() * 0.3, "normal".to_string())
                };

                let blade = BladeMaintenanceInfo {
                    turbine_id: turbine_id.clone(),
                    blade_id: blade_id.to_string(),
                    health_score,
                    severity_level: severity,
                    damage_types,
                    fatigue_damage: fatigue.as_ref().map(|f| f.cumulative_damage).unwrap_or(0.5),
                    remaining_life_hours: fatigue.as_ref().map(|f| f.remaining_life_hours).unwrap_or(60000.0),
                    last_inspection: Utc::now() - Duration::days(30),
                    estimated_repair_cost: self.estimate_repair_cost(&damage_types),
                    estimated_downtime_hours: self.estimate_downtime(&damage_types),
                    required_parts: self.get_required_parts_for_damage(&damage_types),
                };

                blades.push(blade);
            }
        }

        blades
    }

    fn simulate_damage_types(&self, turbine_num: i32, blade_id: &str) -> Vec<DamageType> {
        use rand::Rng;
        let mut rng = rand::thread_rng();
        let mut types = Vec::new();

        let factor = (turbine_num as f64) / 5.0 + match blade_id {
            "A" => 0.0,
            "B" => 0.1,
            "C" => -0.05,
            _ => 0.0,
        };

        if rng.gen::<f64>() < 0.3 + factor * 0.3 {
            types.push(DamageType::MatrixCracking);
        }
        if rng.gen::<f64>() < 0.15 + factor * 0.2 {
            types.push(DamageType::FiberBreakage);
        }
        if rng.gen::<f64>() < 0.2 + factor * 0.2 {
            types.push(DamageType::Delamination);
        }
        if rng.gen::<f64>() < 0.1 + factor * 0.1 {
            types.push(DamageType::LeadingEdgeErosion);
        }

        if types.is_empty() {
            types.push(DamageType::None);
        }

        types
    }

    fn calculate_blade_priority(&self, blade: &BladeMaintenanceInfo, method: &str) -> MaintenancePriority {
        let base_score = match method {
            "AHP" => self.calculate_ahp_score(blade),
            "TOPSIS" | _ => self.calculate_topsis_score(blade),
        };

        let (adjusted_score, parts_availability, stale_inventory_parts) = 
            self.adjust_priority_for_inventory(blade, base_score);

        let priority_level = if adjusted_score >= 0.85 {
            "emergency".to_string()
        } else if adjusted_score >= 0.7 {
            "high".to_string()
        } else if adjusted_score >= 0.5 {
            "medium".to_string()
        } else {
            "low".to_string()
        };

        MaintenancePriority {
            turbine_id: blade.turbine_id.clone(),
            blade_id: blade.blade_id.clone(),
            priority_score: adjusted_score,
            base_score,
            inventory_adjustment: adjusted_score - base_score,
            priority_level,
            severity: blade.severity_level.clone(),
            fatigue_damage: blade.fatigue_damage,
            health_score: blade.health_score,
            estimated_cost: blade.estimated_repair_cost,
            estimated_downtime_hours: blade.estimated_downtime_hours,
            parts_availability_score: Some(parts_availability),
            stale_inventory_parts: Some(stale_inventory_parts),
        }
    }

    fn calculate_topsis_score(&self, blade: &BladeMaintenanceInfo) -> f64 {
        let severity_score = if blade.severity_level == "critical" {
            1.0
        } else if blade.severity_level == "severe" {
            0.8
        } else if blade.severity_level == "moderate" {
            0.6
        } else if blade.severity_level == "mild" {
            0.4
        } else {
            0.2
        };

        let fatigue_score = blade.fatigue_damage.min(1.0);
        
        let health_score = 1.0 - blade.health_score.clamp(0.0, 1.0);
        
        let cost_score = (blade.estimated_repair_cost / 50000.0).clamp(0.0, 1.0);
        
        let downtime_score = (blade.estimated_downtime_hours / 168.0).clamp(0.0, 1.0);

        let mut score = 0.0;
        score += severity_score * self.ahp_criteria.severity_weight;
        score += fatigue_score * self.ahp_criteria.fatigue_weight;
        score += health_score * self.ahp_criteria.risk_weight;
        score += cost_score * self.ahp_criteria.cost_weight;
        score += downtime_score * 0.10;

        score.min(1.0)
    }

    fn calculate_ahp_score(&self, blade: &BladeMaintenanceInfo) -> f64 {
        self.calculate_topsis_score(blade)
    }

    fn get_wind_farm_accessibility(&self) -> WindFarmAccessibility {
        use rand::Rng;
        let mut rng = rand::thread_rng();

        let access_score = 0.3 + rng.gen::<f64>() * 0.5;
        let weather_score = 0.4 + rng.gen::<f64>() * 0.5;
        let vessel_score = 0.5 + rng.gen::<f64>() * 0.4;

        WindFarmAccessibility {
            overall_score: (access_score + weather_score + vessel_score) / 3.0,
            weather_score,
            vessel_availability: vessel_score,
            tide_window_hours: 6.0 + rng.gen::<f64>() * 3.0,
            next_access_window: Utc::now() + Duration::hours(rng.gen_range(0..72)),
        }
    }

    fn predict_sail_windows(&self, accessibility: &WindFarmAccessibility) -> Vec<SailWindow> {
        use rand::Rng;
        let mut rng = rand::thread_rng();
        let mut windows = Vec::new();

        for i in 0..5 {
            let start_time = Utc::now() + Duration::hours((i as i64) * 24 + rng.gen_range(6..18));
            let duration = 4.0 + rng.gen::<f64>() * 6.0;
            
            let window = SailWindow {
                start_time,
                end_time: start_time + Duration::hours(duration as i64),
                wind_speed: 5.0 + rng.gen::<f64>() * 8.0,
                wave_height: 0.5 + rng.gen::<f64>() * 2.0,
                visibility: 3.0 + rng.gen::<f64>() * 7.0,
                precipitation: rng.gen::<f64>() * 2.0,
                suitability_score: 0.3 + rng.gen::<f64>() * 0.7,
            };

            if window.wind_speed < self.config.max_wind_speed_for_sail
                && window.wave_height < self.config.max_wave_height_for_sail
                && window.visibility > self.config.min_visibility_km {
                windows.push(window);
            }
        }

        windows.sort_by(|a, b| b.suitability_score.partial_cmp(&a.suitability_score).unwrap_or(std::cmp::Ordering::Equal));
        windows
    }

    fn estimate_repair_cost(&self, damage_types: &[DamageType]) -> f64 {
        let mut cost = 0.0;
        for damage in damage_types {
            cost += match damage {
                DamageType::MatrixCracking => 15000.0,
                DamageType::FiberBreakage => 35000.0,
                DamageType::Delamination => 25000.0,
                DamageType::LeadingEdgeErosion => 8000.0,
                DamageType::LightningDamage => 50000.0,
                _ => 5000.0,
            };
        }
        cost
    }

    fn estimate_downtime(&self, damage_types: &[DamageType]) -> f64 {
        let mut hours = 0.0;
        for damage in damage_types {
            hours += match damage {
                DamageType::MatrixCracking => 8.0,
                DamageType::FiberBreakage => 24.0,
                DamageType::Delamination => 16.0,
                DamageType::LeadingEdgeErosion => 4.0,
                DamageType::LightningDamage => 48.0,
                _ => 2.0,
            };
        }
        hours
    }

    fn get_required_parts_for_damage(&self, damage_types: &[DamageType]) -> Vec<SparePart> {
        let db = self.spare_parts_database.lock();
        let mut parts = Vec::new();

        for damage in damage_types {
            match damage {
                DamageType::MatrixCracking => {
                    if let Some(part) = db.get("BLD-ADH-003") {
                        parts.push(part.clone());
                    }
                }
                DamageType::FiberBreakage | DamageType::Delamination => {
                    if let Some(part) = db.get("BLD-REP-002") {
                        parts.push(part.clone());
                    }
                }
                _ => {}
            }
        }

        parts
    }

    pub async fn generate_maintenance_plan(
        &self,
        time_horizon_days: Option<u32>,
    ) -> Option<MaintenancePlan> {
        let time_horizon = time_horizon_days.unwrap_or(self.config.time_horizon_days);
        let decision = self.generate_maintenance_priorities(None).await;

        let high_priority: Vec<&MaintenancePriority> = decision.priorities.iter()
            .filter(|p| p.priority_level == "emergency" || p.priority_level == "high")
            .collect();

        if high_priority.is_empty() {
            return None;
        }

        let mut scheduled = Vec::new();
        let mut parts_summary: HashMap<String, u32> = HashMap::new();

        for (i, priority) in high_priority.iter().enumerate() {
            let sail_window = decision.sail_windows.get(i.min(decision.sail_windows.len() - 1));
            
            let required_parts = self.get_required_parts_for_damage(
                &self.simulate_damage_types(1, &priority.blade_id)
            );

            for part in &required_parts {
                *parts_summary.entry(part.part_number.clone()).or_insert(0) += part.quantity_required;
            }

            scheduled.push(ScheduledMaintenance {
                turbine_id: priority.turbine_id.clone(),
                blade_id: priority.blade_id.clone(),
                priority_score: priority.priority_score,
                priority_level: priority.priority_level.clone(),
                scheduled_date: sail_window.map(|w| w.start_time).unwrap_or(Utc::now() + Duration::days(i as i64 * 3)),
                estimated_duration_hours: priority.estimated_downtime_hours,
                estimated_cost: priority.estimated_cost,
                required_parts: required_parts.clone(),
                crew_size: self.config.default_crew_size,
                special_equipment: vec!["高空作业平台".to_string(), "超声波检测仪".to_string()],
            });
        }

        let total_parts_cost: f64 = parts_summary.iter()
            .map(|(part_num, qty)| {
                let db = self.spare_parts_database.lock();
                db.get(part_num).map(|p| p.unit_price * *qty as f64).unwrap_or(0.0)
            })
            .sum();

        let total_labor_cost: f64 = scheduled.iter()
            .map(|s| s.estimated_duration_hours * 150.0 * self.config.default_crew_size as f64)
            .sum();

        let total_cost = total_parts_cost + total_labor_cost;

        let plan = MaintenancePlan {
            plan_id: format!("PLAN-{}", Uuid::new_v4()),
            time_horizon_days: time_horizon,
            scheduled_maintenance: scheduled,
            parts_summary,
            total_estimated_cost: total_cost,
            total_estimated_labor_hours: scheduled.iter().map(|s| s.estimated_duration_hours).sum(),
            generated_at: Utc::now(),
        };

        let key = format!("{}", Utc::now().date_naive());
        self.plan_history.lock().insert(key, plan.clone());

        Some(plan)
    }

    pub fn get_inventory_sync_sender(&self) -> tokio::sync::mpsc::Sender<InventorySyncMessage> {
        self.inventory_sync_sender.clone()
    }
}

impl Clone for RepairDecisionMaker {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            influxdb: self.influxdb.clone(),
            fatigue_predictor: self.fatigue_predictor.clone(),
            lightning_assessor: self.lightning_assessor.clone(),
            inventory_service: self.inventory_service.clone(),
            decision_history: self.decision_history.clone(),
            plan_history: self.plan_history.clone(),
            ahp_criteria: self.ahp_criteria.clone(),
            spare_parts_database: self.spare_parts_database.clone(),
            inventory_sync_sender: self.inventory_sync_sender.clone(),
            last_inventory_sync: self.last_inventory_sync.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use crate::services::fatigue_predictor::config::FatigueConfig;
    use crate::services::fatigue_predictor::damage_calculator::DamageCalculator;
    use crate::services::lightning_assessor::config::LightningConfig;

    fn create_test_service() -> RepairDecisionMaker {
        let config = RepairConfig::default();
        let (fatigue_tx, _) = tokio::sync::mpsc::channel(10);
        let (lightning_tx, _) = tokio::sync::mpsc::channel(10);
        let (inventory_tx, _) = tokio::sync::mpsc::channel(10);
        
        RepairDecisionMaker::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            Arc::new(FatiguePredictor::new(
                FatigueConfig::default(),
                Arc::new(InfluxDBService::new(Default::default()).unwrap()),
                Arc::new(DamageCalculator::new(FatigueConfig::default())),
                fatigue_tx,
            )),
            Arc::new(LightningAssessor::new(
                LightningConfig::default(),
                Arc::new(InfluxDBService::new(Default::default()).unwrap()),
                lightning_tx,
            )),
            Arc::new(InventorySyncService::new(Default::default())),
            inventory_tx,
        )
    }

    fn create_test_blade_status(
        blade_id: &str,
        damage_score: f64,
        remaining_life: f64,
    ) -> BladeStatus {
        BladeStatus {
            blade_id: blade_id.to_string(),
            damage_type: if damage_score > 0.7 {
                vec!["lightning".to_string(), "fatigue".to_string()]
            } else {
                vec!["fatigue".to_string()]
            },
            damage_severity: (damage_score * 5.0) as i32,
            cumulative_damage: damage_score,
            remaining_life_hours: remaining_life,
            lightning_damage: if damage_score > 0.7 {
                Some(LightningDamageStatus {
                    probability: 0.8,
                    severity: 4,
                    attachment_points: vec![],
                })
            } else {
                None
            },
        }
    }

    #[test]
    fn test_calculate_ahp_weights() {
        let service = create_test_service();
        
        let weights = service.calculate_ahp_weights();
        
        assert_relative_eq!(weights.values().sum::<f64>(), 1.0, epsilon = 0.01);
        assert!(weights.get("damage_severity").unwrap_or(&0.0) > &0.15);
        assert!(weights.get("remaining_life").unwrap_or(&0.0) > &0.15);
        assert!(weights.get("spare_part_availability").unwrap_or(&0.0) > &0.0);
    }

    #[test]
    fn test_check_consistency_ratio() {
        let service = create_test_service();
        
        let consistent = service.check_consistency_ratio();
        
        assert!(consistent);
    }

    #[test]
    fn test_apply_topsis_multiple_blades() {
        let service = create_test_service();
        
        let blades = vec![
            create_test_blade_status("A", 0.85, 1000.0),
            create_test_blade_status("B", 0.5, 5000.0),
            create_test_blade_status("C", 0.3, 10000.0),
        ];
        
        let weights = service.calculate_ahp_weights();
        let ranked = service.apply_topsis(&blades, &weights);
        
        assert_eq!(ranked.len(), 3);
        assert_eq!(ranked[0].blade_id, "A");
        assert_eq!(ranked[1].blade_id, "B");
        assert_eq!(ranked[2].blade_id, "C");
        assert!(ranked[0].topsis_score >= ranked[1].topsis_score);
        assert!(ranked[1].topsis_score >= ranked[2].topsis_score);
    }

    #[test]
    fn test_apply_topsis_single_blade() {
        let service = create_test_service();
        
        let blades = vec![
            create_test_blade_status("A", 0.6, 2000.0),
        ];
        
        let weights = service.calculate_ahp_weights();
        let ranked = service.apply_topsis(&blades, &weights);
        
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].blade_id, "A");
    }

    #[test]
    fn test_apply_topsis_empty() {
        let service = create_test_service();
        
        let weights = service.calculate_ahp_weights();
        let ranked = service.apply_topsis(&[], &weights);
        
        assert!(ranked.is_empty());
    }

    #[test]
    fn test_adjust_priority_by_inventory_high_availability() {
        let service = create_test_service();
        
        let adjusted = service.adjust_priority_by_inventory(0.8, 0.9);
        
        assert!(adjusted > 0.8);
        assert!(adjusted <= 1.0);
    }

    #[test]
    fn test_adjust_priority_by_inventory_low_availability() {
        let service = create_test_service();
        
        let adjusted = service.adjust_priority_by_inventory(0.8, 0.1);
        
        assert!(adjusted < 0.8);
        assert!(adjusted >= 0.0);
    }

    #[test]
    fn test_calculate_spare_part_requirements() {
        let service = create_test_service();
        
        let blades = vec![
            create_test_blade_status("A", 0.85, 1000.0),
            create_test_blade_status("B", 0.5, 5000.0),
        ];
        
        let requirements = service.calculate_spare_part_requirements(&blades);
        
        assert!(!requirements.is_empty());
        for req in &requirements {
            assert!(req.quantity_needed >= 1);
        }
    }

    #[test]
    fn test_calculate_spare_part_requirements_no_damage() {
        let service = create_test_service();
        
        let blades = vec![
            create_test_blade_status("A", 0.1, 20000.0),
        ];
        
        let requirements = service.calculate_spare_part_requirements(&blades);
        
        assert!(requirements.is_empty());
    }

    #[test]
    fn test_suggest_access_windows() {
        let service = create_test_service();
        
        let windows = service.suggest_access_windows();
        
        assert_eq!(windows.len(), 3);
        for window in &windows {
            assert!(window.feasibility > 0.0);
            assert!(window.feasibility <= 1.0);
        }
    }

    #[test]
    fn test_determine_repair_urgency() {
        let service = create_test_service();
        
        assert_eq!(service.determine_repair_urgency(0.9), "immediate");
        assert_eq!(service.determine_repair_urgency(0.7), "short_term");
        assert_eq!(service.determine_repair_urgency(0.5), "medium_term");
        assert_eq!(service.determine_repair_urgency(0.2), "long_term");
    }

    #[test]
    fn test_select_repair_strategy() {
        let service = create_test_service();
        
        let blades = vec![
            create_test_blade_status("A", 0.9, 500.0),
            create_test_blade_status("B", 0.3, 15000.0),
        ];
        
        for blade in &blades {
            let strategy = service.select_repair_strategy(blade, 0.7);
            assert!(!strategy.is_empty());
        }
    }

    #[test]
    fn test_select_repair_strategy_tip_damage() {
        let service = create_test_service();
        
        let blade = BladeStatus {
            blade_id: "A".to_string(),
            damage_type: vec!["lightning".to_string()],
            damage_severity: 4,
            cumulative_damage: 0.8,
            remaining_life_hours: 1000.0,
            lightning_damage: Some(LightningDamageStatus {
                probability: 0.8,
                severity: 4,
                attachment_points: vec![LightningAttachmentPoint {
                    section: "tip".to_string(),
                    position: 0.9,
                    confidence: 0.85,
                }],
            }),
        };
        
        let strategy = service.select_repair_strategy(&blade, 0.7);
        assert!(strategy.contains("Reinforce tip"));
    }

    #[test]
    fn test_get_inventory_sync_sender() {
        let service = create_test_service();
        
        let sender = service.get_inventory_sync_sender();
        assert!(sender.capacity() > 0);
    }

    #[test]
    fn test_get_recent_decisions_empty() {
        let service = create_test_service();
        
        let decisions = service.get_recent_decisions(None, 10);
        assert!(decisions.is_empty());
    }
}
