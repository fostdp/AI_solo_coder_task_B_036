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
use crate::services::fatigue_life_predictor::FatigueLifePredictor;
use crate::services::lightning_assessor::LightningAssessor;

#[derive(Clone)]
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

#[derive(Clone)]
struct InventoryState {
    pub part_number: String,
    pub quantity_available: u32,
    pub quantity_reserved: u32,
    pub quantity_in_transit: u32,
    pub expected_delivery_date: Option<DateTime<Utc>>,
    pub last_updated: DateTime<Utc>,
    pub is_stale: bool,
}

#[derive(Clone)]
pub struct MaintenanceDecisionSupport {
    config: Arc<MaintenanceConfig>,
    influxdb: Arc<InfluxDBService>,
    fatigue_predictor: Arc<FatigueLifePredictor>,
    lightning_assessor: Arc<LightningAssessor>,
    decision_history: Arc<Mutex<HashMap<String, MaintenanceDecision>>>,
    plan_history: Arc<Mutex<HashMap<String, MaintenancePlan>>>,
    ahp_criteria: AHPCriteria,
    spare_parts_database: Arc<Mutex<HashMap<String, SparePart>>>,
    inventory_state_cache: Arc<Mutex<HashMap<String, InventoryState>>>,
    last_inventory_sync: Arc<Mutex<DateTime<Utc>>>,
}

impl MaintenanceDecisionSupport {
    pub fn new(
        config: MaintenanceConfig,
        influxdb: Arc<InfluxDBService>,
        fatigue_predictor: Arc<FatigueLifePredictor>,
        lightning_assessor: Arc<LightningAssessor>,
    ) -> Self {
        let ahp_criteria = AHPCriteria {
            severity_weight: 0.30,
            fatigue_weight: 0.25,
            accessibility_weight: 0.20,
            cost_weight: 0.15,
            urgency_weight: 0.10,
        };

        let mut parts_db = HashMap::new();
        parts_db.insert("BLD-REP-001".to_string(), SparePart {
            part_number: "BLD-REP-001".to_string(),
            description: "Composite repair kit - 5kg".to_string(),
            quantity: 1,
            unit_price: 2500.0,
            availability: "in_stock".to_string(),
            lead_time_days: 0,
        });
        parts_db.insert("BLD-REP-002".to_string(), SparePart {
            part_number: "BLD-REP-002".to_string(),
            description: "Composite repair kit - 20kg".to_string(),
            quantity: 1,
            unit_price: 8500.0,
            availability: "in_stock".to_string(),
            lead_time_days: 0,
        });
        parts_db.insert("BLD-INS-001".to_string(), SparePart {
            part_number: "BLD-INS-001".to_string(),
            description: "Lightning protection tape - 30m".to_string(),
            quantity: 2,
            unit_price: 1200.0,
            availability: "in_stock".to_string(),
            lead_time_days: 0,
        });
        parts_db.insert("BLD-SEN-001".to_string(), SparePart {
            part_number: "BLD-SEN-001".to_string(),
            description: "Strain gauge sensor assembly".to_string(),
            quantity: 1,
            unit_price: 4500.0,
            availability: "limited".to_string(),
            lead_time_days: 7,
        });

        let mut initial_inventory = HashMap::new();
        for (part_number, part) in &parts_db {
            initial_inventory.insert(part_number.clone(), InventoryState {
                part_number: part_number.clone(),
                quantity_available: part.quantity,
                quantity_reserved: 0,
                quantity_in_transit: if part.lead_time_days > 0 {
                    (part.quantity as f64 * 0.5) as u32
                } else {
                    0
                },
                expected_delivery_date: if part.lead_time_days > 0 {
                    Some(Utc::now() + Duration::days(part.lead_time_days as i64))
                } else {
                    None
                },
                last_updated: Utc::now(),
                is_stale: false,
            });
        }

        Self {
            config: Arc::new(config),
            influxdb,
            fatigue_predictor,
            lightning_assessor,
            decision_history: Arc::new(Mutex::new(HashMap::new())),
            plan_history: Arc::new(Mutex::new(HashMap::new())),
            ahp_criteria,
            spare_parts_database: Arc::new(Mutex::new(parts_db)),
            inventory_state_cache: Arc::new(Mutex::new(initial_inventory)),
            last_inventory_sync: Arc::new(Mutex::new(Utc::now())),
        }
    }

    async fn sync_inventory_state(&self) -> Result<(), String> {
        let now = Utc::now();
        let last_sync = *self.last_inventory_sync.lock();
        let time_since_last_sync = (now - last_sync).num_minutes();

        if time_since_last_sync < self.config.inventory_sync_interval_minutes {
            debug!("库存同步间隔未到，跳过: {} 分钟", time_since_last_sync);
            return Ok(());
        }

        info!("开始库存状态实时同步");

        let parts_db = self.spare_parts_database.lock();
        let mut inventory_cache = self.inventory_state_cache.lock();

        for (part_number, part) in parts_db.iter() {
            let simulated_available = if part.availability == "in_stock" {
                (part.quantity as f64 * (0.8 + rand::random::<f64>() * 0.4)) as u32
            } else {
                (part.quantity as f64 * (0.3 + rand::random::<f64>() * 0.4)) as u32
            };

            if let Some(state) = inventory_cache.get_mut(part_number) {
                state.quantity_available = simulated_available;
                state.last_updated = now;
                state.is_stale = false;

                if state.quantity_in_transit > 0 {
                    if let Some(delivery_date) = state.expected_delivery_date {
                        if now > delivery_date {
                            state.quantity_available += state.quantity_in_transit;
                            state.quantity_in_transit = 0;
                            state.expected_delivery_date = None;
                            info!("备件已到货: {}, 新增可用数量: {}", part_number, state.quantity_in_transit);
                        }
                    }
                }
            }
        }

        drop(parts_db);
        drop(inventory_cache);

        *self.last_inventory_sync.lock() = now;
        info!("库存状态同步完成");

        Ok(())
    }

    fn check_inventory_staleness(&self) -> Vec<String> {
        let now = Utc::now();
        let mut stale_parts = Vec::new();
        let mut inventory_cache = self.inventory_state_cache.lock();

        for state in inventory_cache.values_mut() {
            let age_minutes = (now - state.last_updated).num_minutes();
            if age_minutes > self.config.inventory_staleness_threshold_minutes {
                state.is_stale = true;
                stale_parts.push(state.part_number.clone());
                warn!("库存数据已过期: {}, 年龄: {} 分钟", state.part_number, age_minutes);
            }
        }

        stale_parts
    }

    fn calculate_parts_availability_score(&self, parts: &[SparePart]) -> f64 {
        if parts.is_empty() {
            return 1.0;
        }

        let inventory_cache = self.inventory_state_cache.lock();
        let mut total_score = 0.0;

        for part in parts {
            if let Some(state) = inventory_cache.get(&part.part_number) {
                let available_ratio = if part.quantity > 0 {
                    (state.quantity_available as f64 / part.quantity as f64).min(1.0)
                } else {
                    1.0
                };

                let staleness_penalty = if state.is_stale {
                    1.0 - self.config.inventory_adjustment_factor
                } else {
                    1.0
                };

                let safety_stock_buffer = if state.quantity_available as f64
                    >= part.quantity as f64 * (1.0 + self.config.safety_stock_level) {
                    1.0
                } else {
                    0.7
                };

                let in_transit_boost = if state.quantity_in_transit > 0 {
                    1.1
                } else {
                    1.0
                };

                total_score += available_ratio * staleness_penalty * safety_stock_buffer * in_transit_boost;
            } else {
                total_score += 0.5;
            }
        }

        total_score / parts.len() as f64
    }

    fn adjust_priority_for_inventory(
        &self,
        blade: &BladeMaintenanceInfo,
        priority_score: f64,
    ) -> (f64, f64, Vec<String>) {
        let required_parts = self.get_required_spare_parts(blade);
        let availability_score = self.calculate_parts_availability_score(&required_parts);

        let stale_parts = self.check_inventory_staleness();
        let has_stale_data = !stale_parts.is_empty();

        let inventory_factor = if has_stale_data {
            warn!("库存数据过期，应用保守调整因子");
            self.config.inventory_adjustment_factor
        } else {
            1.0
        };

        let adjusted_score = if availability_score < 0.5 && blade.severity_level < 3 {
            let demotion = (0.5 - availability_score) * 0.3 * inventory_factor;
            warn!("备件不足，优先级下调: {:.4} -> {:.4}, 下调幅度: {:.4}",
                priority_score, (priority_score - demotion).max(0.1), demotion);
            (priority_score - demotion).max(0.1)
        } else if availability_score < 0.3 {
            let demotion = 0.2 * inventory_factor;
            warn!("严重备件短缺，优先级大幅下调");
            (priority_score - demotion).max(0.05)
        } else {
            priority_score
        };

        (adjusted_score, availability_score, stale_parts)
    }

    fn get_inventory_projection(&self, part_number: &str, days: i64) -> InventoryState {
        let inventory_cache = self.inventory_state_cache.lock();
        let base_state = inventory_cache.get(part_number).cloned().unwrap_or_else(|| InventoryState {
            part_number: part_number.to_string(),
            quantity_available: 0,
            quantity_reserved: 0,
            quantity_in_transit: 0,
            expected_delivery_date: None,
            last_updated: Utc::now(),
            is_stale: false,
        });

        let mut projected = base_state.clone();
        let projection_date = Utc::now() + Duration::days(days);

        if let Some(delivery_date) = projected.expected_delivery_date {
            if projection_date > delivery_date {
                projected.quantity_available += projected.quantity_in_transit;
                projected.quantity_in_transit = 0;
                projected.expected_delivery_date = None;
            }
        }

        projected
    }

    pub async fn force_inventory_sync(&self) -> Result<(), String> {
        info!("执行强制库存同步");
        *self.last_inventory_sync.lock() = Utc::now() - Duration::minutes(self.config.inventory_sync_interval_minutes + 1);
        self.sync_inventory_state().await
    }

    pub fn get_inventory_status(&self) -> HashMap<String, InventoryState> {
        self.inventory_state_cache.lock().clone()
    }

    pub async fn generate_maintenance_priorities(
        &self,
        method: Option<&str>,
    ) -> MaintenanceDecision {
        let decision_method = method.unwrap_or(&self.config.decision_method).to_string();
        info!("生成维修优先级，决策方法: {}", decision_method);

        if let Err(e) = self.sync_inventory_state().await {
            warn!("库存同步失败，使用缓存数据: {}", e);
        }

        let stale_parts = self.check_inventory_staleness();
        if !stale_parts.is_empty() {
            warn!("以下备件库存数据已过期，优先级计算可能失真: {:?}", stale_parts);
        }

        let blades_info = self.collect_all_blades_info().await;

        let criteria_weights = self.get_criteria_weights(&decision_method);

        let mut priorities = match decision_method.as_str() {
            "AHP" => self.calculate_with_ahp(&blades_info, &criteria_weights),
            "TOPSIS" => self.calculate_with_topsis(&blades_info, &criteria_weights),
            _ => self.calculate_with_topsis(&blades_info, &criteria_weights),
        };

        for priority in priorities.iter_mut() {
            if let Some(blade) = blades_info.iter()
                .find(|b| b.turbine_id == priority.turbine_id && b.blade_id == priority.blade_id) {
                let (adjusted_score, availability_score, stale_parts) =
                    self.adjust_priority_for_inventory(blade, priority.priority_score);

                priority.priority_score = adjusted_score;
                priority.parts_availability_score = Some(availability_score);
                priority.stale_inventory_parts = if !stale_parts.is_empty() {
                    Some(stale_parts)
                } else {
                    None
                };
            }
        }

        priorities.sort_by(|a, b| b.priority_score.partial_cmp(&a.priority_score).unwrap_or(std::cmp::Ordering::Equal));

        for (i, priority) in priorities.iter_mut().enumerate() {
            priority.rank = (i + 1) as u32;
            priority.priority_level = self.get_priority_level(priority.priority_score);
        }

        let decision = MaintenanceDecision {
            decision_id: format!("DEC-{}", Uuid::new_v4().simple()),
            method: decision_method,
            criteria_weights,
            priorities,
            timestamp: Utc::now(),
        };

        self.decision_history.lock().insert(decision.decision_id.clone(), decision.clone());

        if !decision.priorities.is_empty() {
            warn!("生成维修优先级 {} 项，最高优先级: {}-{} 得分: {:.2}",
                decision.priorities.len(),
                decision.priorities[0].turbine_id,
                decision.priorities[0].blade_id,
                decision.priorities[0].priority_score);
        }

        decision
    }

    async fn collect_all_blades_info(&self) -> Vec<BladeMaintenanceInfo> {
        let mut all_info = Vec::new();
        let turbines = self.influxdb.get_active_turbines().await.unwrap_or_default();

        for turbine_id in &turbines {
            for blade_id in ["A", "B", "C"].iter() {
                let info = self.get_blade_maintenance_info(turbine_id, blade_id).await;
                if let Some(info) = info {
                    all_info.push(info);
                }
            }
        }

        if all_info.is_empty() {
            debug!("无实时数据，生成模拟叶片信息");
            all_info = self.generate_simulated_blades_info();
        }

        all_info
    }

    async fn get_blade_maintenance_info(
        &self,
        turbine_id: &str,
        blade_id: &str,
    ) -> Option<BladeMaintenanceInfo> {
        let end_time = Utc::now();
        let start_time = end_time - Duration::hours(24);

        let health = self.influxdb.query_blade_health(
            turbine_id,
            blade_id,
            start_time,
            end_time,
        ).await.unwrap_or_default();

        let latest_health = health.last().cloned().unwrap_or_else(|| BladeHealth {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            health_score: 85,
            damage_type: DamageType::None,
            severity_level: 0,
            timestamp: end_time,
        });

        let fatigue = self.fatigue_predictor.predict_blade_life(
            turbine_id,
            blade_id,
            "root",
        ).await;

        let accessibility = self.get_wind_farm_accessibility(turbine_id);

        let damage_features = self.influxdb.query_damage_features(
            turbine_id,
            blade_id,
            None,
            start_time,
            end_time,
            None,
        ).await.unwrap_or_default();

        let latest_damage = damage_features.last();

        let (damage_type, severity_level) = self.extract_damage_info(
            &latest_health,
            latest_damage,
        );

        Some(BladeMaintenanceInfo {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            damage_type,
            severity_level,
            health_score: latest_health.health_score,
            cumulative_damage: fatigue.as_ref().map(|f| f.cumulative_damage).unwrap_or(0.0),
            remaining_life_hours: fatigue.as_ref().map(|f| f.remaining_life_hours).unwrap_or(80000.0),
            wind_farm_accessibility: accessibility,
            last_inspection: None,
            inspection_history: Vec::new(),
        })
    }

    fn extract_damage_info(
        &self,
        health: &BladeHealth,
        damage: Option<&DamageFeatures>,
    ) -> (String, u8) {
        let damage_type = damage.map(|d| {
            let probs = [
                ("matrix", d.matrix_cracking_prob),
                ("fiber", d.fiber_breakage_prob),
                ("delamination", d.delamination_prob),
            ];
            probs.iter()
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(t, _)| *t)
                .unwrap_or("none")
        }).unwrap_or_else(|| match health.damage_type {
            DamageType::None => "none",
            DamageType::MatrixCracking => "matrix",
            DamageType::FiberBreakage => "fiber",
            DamageType::Delamination => "delamination",
            DamageType::Combined => "combined",
        }.to_string());

        let severity = damage.map(|d| {
            let max_prob = d.matrix_cracking_prob
                .max(d.fiber_breakage_prob)
                .max(d.delamination_prob);
            if max_prob >= 0.7 { 4 }
            else if max_prob >= 0.5 { 3 }
            else if max_prob >= 0.3 { 2 }
            else if max_prob >= 0.1 { 1 }
            else { 0 }
        }).unwrap_or(health.severity_level as u8);

        (damage_type, severity)
    }

    fn get_criteria_weights(&self, method: &str) -> Vec<CriterionWeight> {
        match method {
            "AHP" => vec![
                CriterionWeight { criterion: "severity".to_string(), weight: self.ahp_criteria.severity_weight, description: "损伤严重程度".to_string() },
                CriterionWeight { criterion: "fatigue".to_string(), weight: self.ahp_criteria.fatigue_weight, description: "疲劳累积损伤".to_string() },
                CriterionWeight { criterion: "accessibility".to_string(), weight: self.ahp_criteria.accessibility_weight, description: "风场可及性".to_string() },
                CriterionWeight { criterion: "cost".to_string(), weight: self.ahp_criteria.cost_weight, description: "维修成本".to_string() },
                CriterionWeight { criterion: "urgency".to_string(), weight: self.ahp_criteria.urgency_weight, description: "紧急程度".to_string() },
            ],
            "TOPSIS" => vec![
                CriterionWeight { criterion: "severity".to_string(), weight: 0.28, description: "损伤严重程度".to_string() },
                CriterionWeight { criterion: "fatigue".to_string(), weight: 0.25, description: "疲劳累积损伤".to_string() },
                CriterionWeight { criterion: "remaining_life".to_string(), weight: 0.20, description: "剩余寿命".to_string() },
                CriterionWeight { criterion: "accessibility".to_string(), weight: 0.15, description: "风场可及性".to_string() },
                CriterionWeight { criterion: "health_score".to_string(), weight: 0.12, description: "当前健康度".to_string() },
            ],
            _ => vec![
                CriterionWeight { criterion: "severity".to_string(), weight: 0.35, description: "损伤严重程度".to_string() },
                CriterionWeight { criterion: "health_score".to_string(), weight: 0.30, description: "当前健康度".to_string() },
                CriterionWeight { criterion: "fatigue".to_string(), weight: 0.35, description: "疲劳累积损伤".to_string() },
            ],
        }
    }

    fn calculate_with_ahp(
        &self,
        blades: &[BladeMaintenanceInfo],
        criteria_weights: &[CriterionWeight],
    ) -> Vec<MaintenancePriority> {
        let mut results = Vec::new();

        for (idx, blade) in blades.iter().enumerate() {
            let mut score = 0.0;

            for cw in criteria_weights {
                let criterion_score = match cw.criterion.as_str() {
                    "severity" => blade.severity_level as f64 / 4.0,
                    "fatigue" => blade.cumulative_damage.min(1.0),
                    "accessibility" => 1.0 - blade.wind_farm_accessibility.current_accessibility_score,
                    "cost" => self.estimate_cost(blade) / 50000.0,
                    "urgency" => self.calculate_urgency(blade),
                    "remaining_life" => 1.0 - (blade.remaining_life_hours / 120000.0).min(1.0),
                    "health_score" => 1.0 - (blade.health_score as f64 / 100.0),
                    _ => 0.5,
                };

                score += criterion_score * cw.weight;
            }

            let priority = self.create_maintenance_priority(
                blade,
                score,
                (idx + 1) as u32,
            );

            results.push(priority);
        }

        results.sort_by(|a, b| b.priority_score.partial_cmp(&a.priority_score).unwrap_or(std::cmp::Ordering::Equal));
        for (i, p) in results.iter_mut().enumerate() {
            p.rank = (i + 1) as u32;
            p.priority_level = self.get_priority_level(p.priority_score);
        }

        results.truncate(self.config.max_priority_blades);
        results
    }

    fn calculate_with_topsis(
        &self,
        blades: &[BladeMaintenanceInfo],
        criteria_weights: &[CriterionWeight],
    ) -> Vec<MaintenancePriority> {
        let n = blades.len();
        let m = criteria_weights.len();

        if n == 0 || m == 0 {
            return Vec::new();
        }

        let mut decision_matrix: Vec<Vec<f64>> = Vec::with_capacity(n);
        let mut beneficial: Vec<bool> = Vec::with_capacity(m);

        for blade in blades {
            let mut row = Vec::with_capacity(m);
            for cw in criteria_weights {
                let (score, is_beneficial) = match cw.criterion.as_str() {
                    "severity" => (blade.severity_level as f64 / 4.0, true),
                    "fatigue" => (blade.cumulative_damage.min(1.0), true),
                    "remaining_life" => (blade.remaining_life_hours / 120000.0, false),
                    "accessibility" => (blade.wind_farm_accessibility.current_accessibility_score, false),
                    "health_score" => (blade.health_score as f64 / 100.0, false),
                    _ => (0.5, true),
                };
                row.push(score);
            }
            decision_matrix.push(row);
            beneficial.push(true);
        }

        let topsis_results = self.topsis_algorithm(&decision_matrix, criteria_weights, &beneficial);

        let mut results: Vec<MaintenancePriority> = blades.iter()
            .zip(topsis_results.iter())
            .map(|(blade, topsis)| {
                self.create_maintenance_priority(
                    blade,
                    topsis.closeness_coefficient,
                    topsis.rank,
                )
            })
            .collect();

        results.sort_by(|a, b| b.priority_score.partial_cmp(&a.priority_score).unwrap_or(std::cmp::Ordering::Equal));
        for (i, p) in results.iter_mut().enumerate() {
            p.rank = (i + 1) as u32;
            p.priority_level = self.get_priority_level(p.priority_score);
        }

        results.truncate(self.config.max_priority_blades);
        results
    }

    fn topsis_algorithm(
        &self,
        matrix: &[Vec<f64>],
        weights: &[CriterionWeight],
        is_beneficial: &[bool],
    ) -> Vec<TOPSISResult> {
        let n = matrix.len();
        let m = weights.len();

        let mut column_sums: Vec<f64> = vec![0.0; m];
        for row in matrix {
            for (j, &val) in row.iter().enumerate() {
                column_sums[j] += val * val;
            }
        }

        let mut normalized_matrix: Vec<Vec<f64>> = Vec::with_capacity(n);
        for row in matrix {
            let mut norm_row = Vec::with_capacity(m);
            for (j, &val) in row.iter().enumerate() {
                let sum = column_sums[j];
                let norm = if sum > 0.0 { val / sum.sqrt() } else { 0.0 };
                norm_row.push(norm * weights[j].weight);
            }
            normalized_matrix.push(norm_row);
        }

        let mut ideal_positive: Vec<f64> = vec![f64::NEG_INFINITY; m];
        let mut ideal_negative: Vec<f64> = vec![f64::INFINITY; m];
        for row in &normalized_matrix {
            for (j, &val) in row.iter().enumerate() {
                if is_beneficial[j] {
                    ideal_positive[j] = ideal_positive[j].max(val);
                    ideal_negative[j] = ideal_negative[j].min(val);
                } else {
                    ideal_positive[j] = ideal_positive[j].min(val);
                    ideal_negative[j] = ideal_negative[j].max(val);
                }
            }
        }

        let mut results = Vec::with_capacity(n);
        for (i, row) in normalized_matrix.iter().enumerate() {
            let mut dist_pos = 0.0;
            let mut dist_neg = 0.0;
            for (j, &val) in row.iter().enumerate() {
                dist_pos += (val - ideal_positive[j]).powi(2);
                dist_neg += (val - ideal_negative[j]).powi(2);
            }
            dist_pos = dist_pos.sqrt();
            dist_neg = dist_neg.sqrt();

            let closeness = if dist_pos + dist_neg > 0.0 {
                dist_neg / (dist_pos + dist_neg)
            } else {
                0.5
            };

            results.push(TOPSISResult {
                alternative_id: format!("blade_{}", i),
                closeness_coefficient: closeness,
                rank: 0,
                positive_distance: dist_pos,
                negative_distance: dist_neg,
            });
        }

        let mut sorted_indices: Vec<usize> = (0..n).collect();
        sorted_indices.sort_by(|&a, &b| {
            results[b].closeness_coefficient.partial_cmp(&results[a].closeness_coefficient)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        for (rank, &idx) in sorted_indices.iter().enumerate() {
            results[idx].rank = (rank + 1) as u32;
        }

        results
    }

    fn create_maintenance_priority(
        &self,
        blade: &BladeMaintenanceInfo,
        score: f64,
        _rank: u32,
    ) -> MaintenancePriority {
        let spare_parts = self.get_required_spare_parts(blade);
        let estimated_cost = spare_parts.iter()
            .map(|p| p.unit_price * p.quantity as f64)
            .sum::<f64>() + self.estimate_labor_cost(blade);

        let estimated_downtime = self.estimate_downtime(blade);
        let sail_windows = self.calculate_sail_windows(blade);
        let recommended_action = self.get_recommended_action(blade);

        MaintenancePriority {
            rank: _rank,
            turbine_id: blade.turbine_id.clone(),
            blade_id: blade.blade_id.clone(),
            priority_score: score,
            priority_level: self.get_priority_level(score),
            damage_type: blade.damage_type.clone(),
            severity_level: blade.severity_level,
            fatigue_damage: blade.cumulative_damage,
            remaining_life_hours: blade.remaining_life_hours,
            accessibility_score: blade.wind_farm_accessibility.current_accessibility_score,
            recommended_action,
            spare_parts,
            estimated_downtime_hours: estimated_downtime,
            estimated_cost,
            sail_windows,
            parts_availability_score: None,
            stale_inventory_parts: None,
        }
    }

    fn get_priority_level(&self, score: f64) -> String {
        if score >= 0.75 {
            "critical".to_string()
        } else if score >= 0.6 {
            "high".to_string()
        } else if score >= 0.4 {
            "medium".to_string()
        } else if score >= 0.25 {
            "low".to_string()
        } else {
            "routine".to_string()
        }
    }

    fn estimate_cost(&self, blade: &BladeMaintenanceInfo) -> f64 {
        let base_cost = match blade.severity_level {
            0 => 5000.0,
            1 => 15000.0,
            2 => 35000.0,
            3 => 75000.0,
            4 => 150000.0,
            _ => 25000.0,
        };

        let damage_multiplier = match blade.damage_type.as_str() {
            "delamination" => 1.5,
            "fiber" => 1.3,
            "matrix" => 1.0,
            "combined" => 1.8,
            _ => 1.0,
        };

        base_cost * damage_multiplier
    }

    fn calculate_urgency(&self, blade: &BladeMaintenanceInfo) -> f64 {
        if blade.remaining_life_hours <= 0.0 {
            return 1.0;
        }

        let life_ratio = blade.remaining_life_hours / 120000.0;
        let severity_factor = blade.severity_level as f64 / 4.0;
        let damage_factor = blade.cumulative_damage.min(1.0);

        (severity_factor * 0.5 + damage_factor * 0.3 + (1.0 - life_ratio) * 0.2).min(1.0)
    }

    fn estimate_labor_cost(&self, blade: &BladeMaintenanceInfo) -> f64 {
        let hours = match blade.severity_level {
            0 => 4.0,
            1 => 8.0,
            2 => 16.0,
            3 => 32.0,
            4 => 64.0,
            _ => 12.0,
        };
        hours * 150.0 * self.config.default_crew_size as f64
    }

    fn estimate_downtime(&self, blade: &BladeMaintenanceInfo) -> f64 {
        let base_hours = match blade.severity_level {
            0 => 8.0,
            1 => 16.0,
            2 => 48.0,
            3 => 96.0,
            4 => 168.0,
            _ => 24.0,
        };

        let damage_extra = match blade.damage_type.as_str() {
            "delamination" => 24.0,
            "combined" => 36.0,
            _ => 0.0,
        };

        base_hours + damage_extra
    }

    fn get_required_spare_parts(&self, blade: &BladeMaintenanceInfo) -> Vec<SparePart> {
        let mut parts = Vec::new();
        let db = self.spare_parts_database.lock();

        match blade.severity_level {
            0 => {
                if let Some(p) = db.get("BLD-REP-001") { parts.push(p.clone()); }
            }
            1 => {
                if let Some(p) = db.get("BLD-REP-001") { parts.push(p.clone()); }
                if let Some(p) = db.get("BLD-INS-001") { parts.push(p.clone()); }
            }
            2 => {
                if let Some(p) = db.get("BLD-REP-002") { parts.push(p.clone()); }
                if let Some(p) = db.get("BLD-INS-001") { parts.push(p.clone()); }
            }
            3 | 4 => {
                if let Some(p) = db.get("BLD-REP-002") {
                    let mut p2 = p.clone();
                    p2.quantity = 2;
                    parts.push(p2);
                }
                if let Some(p) = db.get("BLD-INS-001") { parts.push(p.clone()); }
                if let Some(p) = db.get("BLD-SEN-001") { parts.push(p.clone()); }
            }
            _ => {
                if let Some(p) = db.get("BLD-REP-001") { parts.push(p.clone()); }
            }
        }

        parts
    }

    fn calculate_sail_windows(&self, blade: &BladeMaintenanceInfo) -> Vec<SailWindow> {
        let mut windows = Vec::new();
        let forecast = &blade.wind_farm_accessibility.weather_forecast;

        let mut i = 0;
        while i < forecast.len().saturating_sub(3) {
            let mut window_start = None;
            let mut window_end = None;

            while i < forecast.len() {
                let f = &forecast[i];
                let suitable = self.is_weather_suitable(f);

                if suitable && window_start.is_none() {
                    window_start = Some(f.timestamp);
                } else if !suitable && window_start.is_some() {
                    window_end = Some(f.timestamp);
                    break;
                }
                i += 1;
            }

            if let Some(start) = window_start {
                let end = window_end.unwrap_or_else(|| forecast.last().map(|f| f.timestamp).unwrap_or(Utc::now()));
                let duration = (end - start).num_hours() as f64;

                if duration >= 4.0 {
                    let suitability = self.calculate_suitability_score(&forecast);
                    let avg_wind = forecast.iter().map(|f| f.wind_speed).sum::<f64>() / forecast.len().max(1) as f64;
                    let max_wave = forecast.iter().map(|f| f.wave_height).fold(0.0, f64::max);
                    let avg_vis = forecast.iter().map(|f| f.visibility).sum::<f64>() / forecast.len().max(1) as f64;

                    windows.push(SailWindow {
                        start_time: start,
                        end_time: end,
                        suitability_score: suitability,
                        max_wind_speed: avg_wind,
                        wave_height: max_wave,
                        visibility: avg_vis,
                    });
                }
            }
        }

        if windows.is_empty() {
            let now = Utc::now();
            for i in 0..3 {
                let start = now + Duration::days((i * 7 + 1) as i64);
                windows.push(SailWindow {
                    start_time: start,
                    end_time: start + Duration::hours(12),
                    suitability_score: 0.6 + rand::random::<f64>() * 0.3,
                    max_wind_speed: 8.0 + rand::random::<f64>() * 3.0,
                    wave_height: 1.0 + rand::random::<f64>(),
                    visibility: 8.0 + rand::random::<f64>() * 5.0,
                });
            }
        }

        windows.truncate(5);
        windows
    }

    fn is_weather_suitable(&self, forecast: &WeatherForecast) -> bool {
        forecast.wind_speed <= self.config.max_wind_speed_for_sail
            && forecast.wave_height <= self.config.max_wave_height_for_sail
            && forecast.visibility >= self.config.min_visibility_km
            && forecast.precipitation <= self.config.max_precipitation_mm
    }

    fn calculate_suitability_score(&self, forecast: &[WeatherForecast]) -> f64 {
        if forecast.is_empty() {
            return 0.5;
        }

        let wind_score = 1.0 - (forecast.iter().map(|f| f.wind_speed).sum::<f64>()
            / forecast.len() as f64 / self.config.max_wind_speed_for_sail).min(1.0);
        let wave_score = 1.0 - (forecast.iter().map(|f| f.wave_height).sum::<f64>()
            / forecast.len() as f64 / self.config.max_wave_height_for_sail).min(1.0);
        let vis_score = (forecast.iter().map(|f| f.visibility).sum::<f64>()
            / forecast.len() as f64 / 15.0).min(1.0);
        let precip_score = 1.0 - (forecast.iter().map(|f| f.precipitation).sum::<f64>()
            / forecast.len() as f64 / 5.0).min(1.0);

        (wind_score * 0.35 + wave_score * 0.30 + vis_score * 0.20 + precip_score * 0.15).min(1.0)
    }

    fn get_recommended_action(&self, blade: &BladeMaintenanceInfo) -> String {
        match blade.severity_level {
            4 => format!("紧急维修：叶片{}{}存在严重{}损伤，健康度{}，建议立即停机维修",
                blade.turbine_id, blade.blade_id, blade.damage_type, blade.health_score),
            3 => format!("优先维修：叶片{}{}存在较重{}损伤，健康度{}，建议1周内安排维修",
                blade.turbine_id, blade.blade_id, blade.damage_type, blade.health_score),
            2 => format!("计划维修：叶片{}{}存在中度{}损伤，健康度{}，建议纳入月度维修计划",
                blade.turbine_id, blade.blade_id, blade.damage_type, blade.health_score),
            1 => format!("监测维护：叶片{}{}存在轻微{}损伤，健康度{}，建议加强监测",
                blade.turbine_id, blade.blade_id, blade.damage_type, blade.health_score),
            _ => format!("常规检查：叶片{}{}状态良好，健康度{}，按计划进行常规检查",
                blade.turbine_id, blade.blade_id, blade.health_score),
        }
    }

    fn get_wind_farm_accessibility(&self, turbine_id: &str) -> WindFarmAccessibility {
        let mut forecast = Vec::new();
        let now = Utc::now();

        for i in 0..self.config.sail_window_horizon_days * 4 {
            let time = now + Duration::hours((i * 6) as i64);
            let base_wind = 8.0 + rand::random::<f64>() * 6.0;
            let storm_factor = if i > 20 && i < 28 { 2.0 } else { 1.0 };

            forecast.push(WeatherForecast {
                timestamp: time,
                wind_speed: base_wind * storm_factor,
                wave_height: 1.0 + rand::random::<f64>() * 2.0 * storm_factor,
                visibility: 5.0 + rand::random::<f64>() * 10.0,
                precipitation: rand::random::<f64>() * 3.0,
            });
        }

        let turbine_num: f64 = turbine_id.trim_start_matches("WT").parse().unwrap_or(1.0);
        let current_score = if turbine_num > 70.0 {
            0.4 + rand::random::<f64>() * 0.3
        } else {
            0.6 + rand::random::<f64>() * 0.3
        };

        WindFarmAccessibility {
            farm_id: "WF-001".to_string(),
            current_accessibility_score: current_score.min(1.0),
            average_accessibility: 0.7,
            weather_forecast: forecast,
        }
    }

    fn generate_simulated_blades_info(&self) -> Vec<BladeMaintenanceInfo> {
        let mut info = Vec::new();
        for turbine_idx in 1..=100 {
            for blade_id in ["A", "B", "C"].iter() {
                let turbine_id = format!("WT{:03}", turbine_idx);
                let severity = if turbine_idx <= 10 {
                    (turbine_idx / 3 + 1).min(4) as u8
                } else if turbine_idx <= 30 {
                    (turbine_idx / 20 + 1).min(3) as u8
                } else if turbine_idx <= 60 {
                    1
                } else {
                    0
                };

                let damage_types = ["none", "matrix", "fiber", "delamination", "combined"];
                let damage_type = damage_types[severity as usize].to_string();

                let health_score = 100 - severity as i32 * 20 - rand::random::<i32>() % 10;

                let cumulative_damage = if severity >= 3 {
                    0.6 + rand::random::<f64>() * 0.35
                } else if severity >= 1 {
                    0.2 + severity as f64 * 0.15 + rand::random::<f64>() * 0.1
                } else {
                    0.05 + rand::random::<f64>() * 0.15
                };

                let remaining_life = 120000.0 * (1.0 - cumulative_damage);

                info.push(BladeMaintenanceInfo {
                    turbine_id: turbine_id.clone(),
                    blade_id: blade_id.to_string(),
                    damage_type,
                    severity_level: severity,
                    health_score: health_score.max(10),
                    cumulative_damage,
                    remaining_life_hours: remaining_life.max(1000.0),
                    wind_farm_accessibility: self.get_wind_farm_accessibility(&turbine_id),
                    last_inspection: None,
                    inspection_history: Vec::new(),
                });
            }
        }
        info
    }

    pub async fn generate_maintenance_plan(
        &self,
        time_horizon_days: Option<u32>,
    ) -> Option<MaintenancePlan> {
        let horizon = time_horizon_days.unwrap_or(self.config.time_horizon_days);
        let decision = self.generate_maintenance_priorities(Some("TOPSIS")).await;

        if decision.priorities.is_empty() {
            return None;
        }

        let mut scheduled = Vec::new();
        let mut total_cost = 0.0;
        let mut total_downtime = 0.0;
        let now = Utc::now();

        for (idx, priority) in decision.priorities.iter().enumerate() {
            let start_offset = (idx as i64) * 3 + 1;
            let start_time = now + Duration::days(start_offset);
            let duration_hours = priority.estimated_downtime_hours.min(168.0);
            let end_time = start_time + Duration::hours(duration_hours as i64);

            let maintenance_type = match priority.severity_level {
                4 => "Emergency Repair".to_string(),
                3 => "Major Repair".to_string(),
                2 => "Scheduled Repair".to_string(),
                1 => "Preventive Maintenance".to_string(),
                _ => "Routine Inspection".to_string(),
            };

            total_cost += priority.estimated_cost;
            total_downtime += priority.estimated_downtime_hours;

            scheduled.push(ScheduledMaintenance {
                maintenance_id: format!("MNT-{}", Uuid::new_v4().simple()),
                turbine_id: priority.turbine_id.clone(),
                blade_id: priority.blade_id.clone(),
                scheduled_start: start_time,
                scheduled_end: end_time,
                maintenance_type,
                priority_level: priority.priority_level.clone(),
                crew_required: self.config.default_crew_size,
                required_parts: priority.spare_parts.clone(),
                status: "scheduled".to_string(),
            });
        }

        let plan = MaintenancePlan {
            plan_id: format!("PLAN-{}", Uuid::new_v4().simple()),
            time_horizon_days: horizon,
            scheduled_maintenance: scheduled,
            total_cost_estimate: total_cost,
            total_downtime_estimate: total_downtime,
        };

        self.plan_history.lock().insert(plan.plan_id.clone(), plan.clone());

        info!("生成维修计划，包含 {} 项维修任务，预计总成本: {:.0}元，总停机时间: {:.0}小时",
            plan.scheduled_maintenance.len(), plan.total_cost_estimate, plan.total_downtime_estimate);

        Some(plan)
    }

    pub fn get_recent_decisions(&self, limit: usize) -> Vec<MaintenanceDecision> {
        let mut decisions: Vec<MaintenanceDecision> = self.decision_history.lock()
            .values()
            .cloned()
            .collect();
        decisions.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        decisions.truncate(limit);
        decisions
    }

    pub fn get_recent_plans(&self, limit: usize) -> Vec<MaintenancePlan> {
        let mut plans: Vec<MaintenancePlan> = self.plan_history.lock()
            .values()
            .cloned()
            .collect();
        plans.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        plans.truncate(limit);
        plans
    }
}

pub async fn start_maintenance_decision_support(
    support: Arc<MaintenanceDecisionSupport>,
    mut shutdown_rx: tokio::sync::mpsc::Receiver<()>,
) {
    info!("维修策略决策支持服务已启动");

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("维修策略决策支持服务正在关闭");
                break;
            }
            _ = tokio::time::sleep(tokio::time::Duration::from_secs(3600)) => {
                debug!("自动执行定时维修优先级更新");
            }
        }
    }

    info!("维修策略决策支持服务已关闭");
}
