use std::collections::HashMap;
use std::sync::Arc;
use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;
use tracing::{info, warn, debug};
use uuid::Uuid;
use crate::models::lightning::{
    LightningStrike, LightningDamageAssessment, DamageIndicator,
    LightningAttachmentPoint, AEMutationSignal, AEFeatures,
};
use crate::models::ae::AEEvent;
use crate::services::influxdb_service::InfluxDBService;

#[derive(Clone)]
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

#[derive(Clone)]
struct LightningAssessmentRecord {
    pub strike_id: String,
    pub assessment: LightningDamageAssessment,
    pub assessed_at: DateTime<Utc>,
    pub attachment_points: Vec<LightningAttachmentPoint>,
    pub event_cluster_id: Option<String>,
}

#[derive(Clone, Debug)]
struct StrikeCluster {
    pub cluster_id: String,
    pub strikes: Vec<LightningStrike>,
    pub start_time: DateTime<Utc>,
    pub end_time: DateTime<Utc>,
}

#[derive(Clone, Debug)]
struct SeparatedAESignal {
    pub strike_id: String,
    pub ae_events: Vec<AEEvent>,
    pub signal_strength: f64,
    pub peak_time: DateTime<Utc>,
}

pub struct LightningAssessor {
    config: Arc<LightningConfig>,
    influxdb: Arc<InfluxDBService>,
    assessment_history: Arc<Mutex<HashMap<String, LightningAssessmentRecord>>>,
    last_assessment: Arc<Mutex<HashMap<String, DateTime<Utc>>>>,
    pending_strikes: Arc<Mutex<HashMap<String, Vec<LightningStrike>>>>,
}

impl LightningAssessor {
    pub fn new(
        config: LightningConfig,
        influxdb: Arc<InfluxDBService>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            influxdb,
            assessment_history: Arc::new(Mutex::new(HashMap::new())),
            last_assessment: Arc::new(Mutex::new(HashMap::new())),
            pending_strikes: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn is_within_monitoring_radius(&self, strike: &LightningStrike) -> bool {
        strike.distance_to_turbine <= self.config.detection_radius_km
    }

    fn cluster_strikes(&self, strikes: &[LightningStrike]) -> Vec<StrikeCluster> {
        if strikes.is_empty() {
            return Vec::new();
        }

        let mut clusters: Vec<StrikeCluster> = Vec::new();
        let mut unassigned: Vec<LightningStrike> = strikes.to_vec();

        while !unassigned.is_empty() {
            let current = unassigned.remove(0);
            let mut cluster_strikes = vec![current.clone()];
            let cluster_start = current.timestamp;
            let mut cluster_end = current.timestamp;

            let mut i = 0;
            while i < unassigned.len() {
                let time_diff = (unassigned[i].timestamp - cluster_start).num_seconds().abs();
                let dist_diff = (unassigned[i].distance_to_turbine - current.distance_to_turbine).abs();

                if time_diff <= self.config.strike_cluster_time_minutes * 60
                    && dist_diff <= self.config.strike_cluster_radius_km {
                    let strike = unassigned.remove(i);
                    if strike.timestamp > cluster_end {
                        cluster_end = strike.timestamp;
                    }
                    cluster_strikes.push(strike);
                } else {
                    i += 1;
                }
            }

            clusters.push(StrikeCluster {
                cluster_id: format!("CLUSTER-{}", Uuid::new_v4()),
                strikes: cluster_strikes,
                start_time: cluster_start,
                end_time: cluster_end,
            });
        }

        clusters.sort_by(|a, b| a.start_time.cmp(&b.start_time));
        clusters
    }

    fn separate_ae_signals(
        &self,
        ae_events: &[AEEvent],
        cluster: &StrikeCluster,
    ) -> Vec<SeparatedAESignal> {
        if ae_events.is_empty() || cluster.strikes.is_empty() {
            return Vec::new();
        }

        let mut separated = Vec::new();

        for strike in &cluster.strikes {
            let strike_time = strike.timestamp;
            let window_before = Duration::seconds(self.config.event_separation_seconds / 2);
            let window_after = Duration::seconds(self.config.event_separation_seconds / 2);

            let mut assigned_events: Vec<AEEvent> = ae_events.iter()
                .filter(|e| {
                    let time_diff = (e.timestamp - strike_time).num_seconds().abs();
                    time_diff <= window_after.num_seconds()
                })
                .cloned()
                .collect();

            assigned_events.sort_by(|a, b| {
                let diff_a = (a.timestamp - strike_time).num_seconds().abs();
                let diff_b = (b.timestamp - strike_time).num_seconds().abs();
                diff_a.cmp(&diff_b)
            });

            if !assigned_events.is_empty() {
                let max_amplitude = assigned_events.iter()
                    .map(|e| e.amplitude)
                    .fold(0.0, f64::max);
                let peak_time = assigned_events.iter()
                    .max_by(|a, b| a.amplitude.partial_cmp(&b.amplitude).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|e| e.timestamp)
                    .unwrap_or(strike_time);

                separated.push(SeparatedAESignal {
                    strike_id: strike.strike_id.clone(),
                    ae_events: assigned_events,
                    signal_strength: max_amplitude,
                    peak_time,
                });
            }
        }

        separated
    }

    fn resolve_signal_overlap(&self, signals: &mut [SeparatedAESignal]) {
        if signals.len() < 2 {
            return;
        }

        signals.sort_by(|a, b| a.peak_time.cmp(&b.peak_time));

        let mut used_timestamps = std::collections::HashSet::new();

        for signal in signals.iter_mut() {
            let mut deduplicated = Vec::new();
            for event in &signal.ae_events {
                let event_key = format!("{}-{}", event.timestamp, event.sensor_id);
                if !used_timestamps.contains(&event_key) {
                    used_timestamps.insert(event_key);
                    deduplicated.push(event.clone());
                }
            }
            signal.ae_events = deduplicated;
        }
    }

    pub async fn assess_multiple_strikes(
        &self,
        strikes: Vec<LightningStrike>,
    ) -> Vec<LightningDamageAssessment> {
        if strikes.is_empty() {
            return Vec::new();
        }

        let turbine_id = strikes[0].turbine_id.clone();

        {
            let mut pending = self.pending_strikes.lock();
            let pending_list = pending.entry(turbine_id.clone()).or_insert_with(Vec::new);
            pending_list.extend(strikes.clone());

            if pending_list.len() > self.config.max_concurrent_strikes * 2 {
                pending_list.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
                pending_list.truncate(self.config.max_concurrent_strikes * 2);
            }
        }

        let clusters = self.cluster_strikes(&strikes);
        info!("检测到 {} 个雷击事件，聚类为 {} 组", strikes.len(), clusters.len());

        let mut results = Vec::new();

        for cluster in &clusters {
            let cluster_start = cluster.start_time - Duration::minutes(self.config.ae_monitoring_window_minutes);
            let cluster_end = cluster.end_time + Duration::minutes(self.config.ae_monitoring_window_minutes);

            let blades = ["A", "B", "C"];
            for blade_id in blades {
                let ae_events = self.influxdb.query_ae_events(
                    &turbine_id,
                    blade_id,
                    None,
                    cluster_start,
                    cluster_end,
                    None,
                ).await.unwrap_or_default();

                let mut separated_signals = self.separate_ae_signals(&ae_events, cluster);
                self.resolve_signal_overlap(&mut separated_signals);

                for strike in &cluster.strikes {
                    let signal = separated_signals.iter()
                        .find(|s| s.strike_id == strike.strike_id);

                    if let Some(signal) = signal {
                        if let Some(assessment) = self.assess_single_strike_with_separated_signal(
                            strike,
                            blade_id,
                            signal,
                            &cluster.cluster_id,
                        ).await {
                            results.push(assessment);
                        }
                    } else {
                        if let Some(assessment) = self.assess_lightning_damage(strike.clone()).await {
                            results.push(assessment);
                        }
                    }
                }
            }
        }

        results.sort_by(|a, b| b.damage_probability.partial_cmp(&a.damage_probability).unwrap_or(std::cmp::Ordering::Equal));
        results
    }

    async fn assess_single_strike_with_separated_signal(
        &self,
        strike: &LightningStrike,
        blade_id: &str,
        signal: &SeparatedAESignal,
        cluster_id: &str,
    ) -> Option<LightningDamageAssessment> {
        let key = format!("{}:{}", strike.turbine_id, strike.strike_id);

        {
            let last_assessments = self.last_assessment.lock();
            if let Some(last) = last_assessments.get(&key) {
                let cooldown = Duration::minutes(self.config.cooldown_minutes);
                if Utc::now() - *last < cooldown {
                    return None;
                }
            }
        }

        if !self.is_within_monitoring_radius(strike) {
            return None;
        }

        info!("使用分离后的AE信号评估雷击: {} (聚类: {})", strike.strike_id, cluster_id);

        let pre_start = strike.timestamp - Duration::minutes(self.config.ae_monitoring_window_minutes);
        let pre_end = strike.timestamp;

        let pre_ae_events = self.influxdb.query_ae_events(
            &strike.turbine_id,
            blade_id,
            None,
            pre_start,
            pre_end,
            None,
        ).await.unwrap_or_default();

        let pre_features = self.calculate_ae_features(&pre_ae_events, pre_start, pre_end);
        let post_features = self.calculate_ae_features(&signal.ae_events, signal.peak_time, signal.peak_time + Duration::seconds(60));

        let mutation_signal = AEMutationSignal {
            turbine_id: strike.turbine_id.clone(),
            blade_id: blade_id.to_string(),
            pre_strike_features: pre_features.clone(),
            post_strike_features: post_features.clone(),
            mutation_ratio: if pre_features.amplitude > 0.0 {
                post_features.amplitude / pre_features.amplitude
            } else {
                if post_features.amplitude > 0.0 { 10.0 } else { 1.0 }
            },
        };

        let (damage_probability, severity_level) = self.calculate_damage_probability(
            strike,
            &mutation_signal,
            &post_features,
        );

        let severity = match severity_level {
            0 => "none",
            1 => "minor",
            2 => "moderate",
            3 => "severe",
            4 => "critical",
            _ => "unknown",
        }.to_string();

        let attachment_section = self.estimate_attachment_section(strike, &post_features);
        let attachment_position = self.estimate_attachment_position(
            strike.distance_to_turbine,
            strike.current_amplitude_ka,
        );

        let damage_indicators = self.calculate_damage_indicators(
            strike,
            &mutation_signal,
            &post_features,
        );

        let recommended_action = self.generate_recommendation(
            severity_level,
            damage_probability,
        );

        let ae_peak_amplitude = signal.ae_events.iter()
            .map(|e| e.amplitude)
            .fold(0.0, f64::max);

        let assessment = LightningDamageAssessment {
            assessment_id: self.create_assessment_id(),
            turbine_id: strike.turbine_id.clone(),
            blade_id: blade_id.to_string(),
            strike_id: strike.strike_id.clone(),
            cluster_id: Some(cluster_id.to_string()),
            severity,
            severity_level,
            damage_probability,
            attachment_section,
            attachment_position,
            damage_indicators,
            ae_peak_amplitude,
            ae_total_events: signal.ae_events.len() as u32,
            recommended_action,
            assessed_at: Utc::now(),
            visual_inspection_required: severity_level >= 2,
            follow_up_hours: match severity_level {
                4 => 1,
                3 => 6,
                2 => 24,
                1 => 72,
                _ => 168,
            },
        };

        let attachment_points = self.calculate_attachment_points(
            strike,
            blade_id,
            severity_level,
        );

        let record = LightningAssessmentRecord {
            strike_id: strike.strike_id.clone(),
            assessment: assessment.clone(),
            assessed_at: Utc::now(),
            attachment_points,
            event_cluster_id: Some(cluster_id.to_string()),
        };

        self.assessment_history.lock().insert(key.clone(), record);
        self.last_assessment.lock().insert(key, Utc::now());

        Some(assessment)
    }

    pub async fn assess_lightning_damage(
        &self,
        strike: LightningStrike,
    ) -> Option<LightningDamageAssessment> {
        let key = format!("{}:{}", strike.turbine_id, strike.strike_id);

        {
            let last_assessments = self.last_assessment.lock();
            if let Some(last) = last_assessments.get(&key) {
                let cooldown = Duration::minutes(self.config.cooldown_minutes);
                if Utc::now() - *last < cooldown {
                    debug!("雷击评估冷却中，跳过评估: {}", strike.strike_id);
                    return None;
                }
            }
        }

        if !self.is_within_monitoring_radius(&strike) {
            debug!("雷击不在监测范围内，距离: {:.1}km", strike.distance_to_turbine);
            return None;
        }

        info!("开始评估雷击损伤: {}, 电流: {:.1}kA, 距离: {:.1}km",
            strike.strike_id, strike.current_amplitude_ka, strike.distance_to_turbine);

        let blades = ["A", "B", "C"];
        let mut best_assessment: Option<LightningDamageAssessment> = None;
        let mut best_probability = 0.0;

        for blade_id in blades {
            let assessment = self.assess_blade_for_strike(&strike, blade_id).await;
            if let Some(assess) = assessment {
                if assess.damage_probability > best_probability {
                    best_probability = assess.damage_probability;
                    best_assessment = Some(assess);
                }
            }
        }

        if let Some(assessment) = &best_assessment {
            let attachment_points = self.calculate_attachment_points(
                &strike,
                &assessment.blade_id,
                assessment.severity_level,
            );

            let record = LightningAssessmentRecord {
                strike_id: strike.strike_id.clone(),
                assessment: assessment.clone(),
                assessed_at: Utc::now(),
                attachment_points,
            };

            self.assessment_history.lock().insert(key.clone(), record);
            self.last_assessment.lock().insert(key, Utc::now());

            if assessment.severity_level >= 2 {
                warn!("雷击损伤评估结果 - 叶片: {}-{}, 严重度: {}, 概率: {:.1}%",
                    assessment.turbine_id, assessment.blade_id,
                    assessment.severity, assessment.damage_probability * 100.0);
            }
        }

        best_assessment
    }

    async fn assess_blade_for_strike(
        &self,
        strike: &LightningStrike,
        blade_id: &str,
    ) -> Option<LightningDamageAssessment> {
        let end_time = strike.timestamp;
        let start_time = end_time - Duration::minutes(self.config.ae_monitoring_window_minutes);
        let post_start = end_time;
        let post_end = end_time + Duration::minutes(self.config.ae_monitoring_window_minutes);

        let pre_ae_events = self.influxdb.query_ae_events(
            &strike.turbine_id,
            blade_id,
            None,
            start_time,
            end_time,
            None,
        ).await.unwrap_or_default();

        let post_ae_events = self.influxdb.query_ae_events(
            &strike.turbine_id,
            blade_id,
            None,
            post_start,
            post_end,
            None,
        ).await.unwrap_or_default();

        let pre_features = self.calculate_ae_features(&pre_ae_events, start_time, end_time);
        let post_features = self.calculate_ae_features(&post_ae_events, post_start, post_end);

        let mutation_signal = AEMutationSignal {
            turbine_id: strike.turbine_id.clone(),
            blade_id: blade_id.to_string(),
            pre_strike_features: pre_features.clone(),
            post_strike_features: post_features.clone(),
            mutation_ratio: if pre_features.amplitude > 0.0 {
                post_features.amplitude / pre_features.amplitude
            } else {
                if post_features.amplitude > 0.0 { 10.0 } else { 1.0 }
            },
        };

        let (damage_probability, severity_level) = self.calculate_damage_probability(
            strike,
            &mutation_signal,
            &post_features,
        );

        let severity = match severity_level {
            0 => "none",
            1 => "minor",
            2 => "moderate",
            3 => "severe",
            4 => "critical",
            _ => "unknown",
        }.to_string();

        let attachment_section = self.estimate_attachment_section(strike, &post_features);
        let attachment_position = self.estimate_attachment_position(
            strike.distance_to_turbine,
            strike.current_amplitude_ka,
        );

        let damage_indicators = self.calculate_damage_indicators(
            strike,
            &mutation_signal,
            &post_features,
        );

        let recommended_action = self.generate_recommendation(
            severity_level,
            damage_probability,
        );

        let ae_peak_amplitude = post_ae_events.iter()
            .map(|e| e.amplitude)
            .fold(0.0, f64::max);

        let ae_energy = post_ae_events.iter()
            .map(|e| e.energy)
            .sum();

        Some(LightningDamageAssessment {
            strike_id: strike.strike_id.clone(),
            turbine_id: strike.turbine_id.clone(),
            blade_id: blade_id.to_string(),
            damage_probability,
            severity_level,
            severity,
            attachment_section,
            attachment_position,
            ae_peak_amplitude,
            ae_energy,
            damage_indicators,
            recommended_action,
            assessment_time: Utc::now(),
        })
    }

    fn calculate_ae_features(
        &self,
        events: &[AEEvent],
        window_start: DateTime<Utc>,
        window_end: DateTime<Utc>,
    ) -> AEFeatures {
        if events.is_empty() {
            return AEFeatures {
                amplitude: 0.0,
                energy: 0.0,
                frequency_peak: 0.0,
                counts: 0.0,
                timestamp: window_end,
            };
        }

        let amplitude = events.iter()
            .map(|e| e.amplitude)
            .fold(0.0, f64::max);

        let energy = events.iter()
            .map(|e| e.energy)
            .sum::<f64>();

        let frequency_peak = events.iter()
            .map(|e| e.frequency_peak)
            .sum::<f64>() / events.len() as f64;

        let counts = events.iter()
            .map(|e| e.counts as f64)
            .sum::<f64>();

        AEFeatures {
            amplitude,
            energy,
            frequency_peak,
            counts,
            timestamp: window_end,
        }
    }

    fn calculate_damage_probability(
        &self,
        strike: &LightningStrike,
        mutation: &AEMutationSignal,
        post_features: &AEFeatures,
    ) -> (f64, u8) {
        let mut probability = 0.0;

        let current_abs = strike.current_amplitude_ka.abs();
        let current_factor = if current_abs >= self.config.critical_current_ka {
            0.8
        } else if current_abs >= self.config.warning_current_ka {
            0.5
        } else {
            0.2
        };
        probability += current_factor * 0.35;

        let distance_factor = 1.0 - (strike.distance_to_turbine / self.config.maximum_strike_distance_km).min(1.0);
        probability += distance_factor * 0.25;

        let mutation_factor = if mutation.mutation_ratio >= self.config.ae_mutation_ratio {
            0.7
        } else if mutation.mutation_ratio >= 2.0 {
            0.4
        } else {
            0.1
        };
        probability += mutation_factor * 0.25;

        let amp_factor = if post_features.amplitude >= self.config.ae_amplitude_threshold_db {
            0.8
        } else if post_features.amplitude >= 75.0 {
            0.4
        } else {
            0.1
        };
        probability += amp_factor * 0.15;

        probability = probability.min(0.99);

        let severity_level = if probability >= 0.85 {
            4
        } else if probability >= 0.7 {
            3
        } else if probability >= 0.5 {
            2
        } else if probability >= 0.3 {
            1
        } else {
            0
        };

        (probability, severity_level)
    }

    fn calculate_damage_indicators(
        &self,
        strike: &LightningStrike,
        mutation: &AEMutationSignal,
        post_features: &AEFeatures,
    ) -> Vec<DamageIndicator> {
        let mut indicators = Vec::new();

        indicators.push(DamageIndicator {
            indicator_type: "lightning_current".to_string(),
            value: strike.current_amplitude_ka.abs(),
            threshold: self.config.warning_current_ka,
            exceeded: strike.current_amplitude_ka.abs() >= self.config.warning_current_ka,
        });

        indicators.push(DamageIndicator {
            indicator_type: "strike_distance".to_string(),
            value: strike.distance_to_turbine,
            threshold: self.config.maximum_strike_distance_km,
            exceeded: strike.distance_to_turbine <= self.config.maximum_strike_distance_km,
        });

        indicators.push(DamageIndicator {
            indicator_type: "ae_mutation_ratio".to_string(),
            value: mutation.mutation_ratio,
            threshold: self.config.ae_mutation_ratio,
            exceeded: mutation.mutation_ratio >= self.config.ae_mutation_ratio,
        });

        indicators.push(DamageIndicator {
            indicator_type: "post_strike_amplitude".to_string(),
            value: post_features.amplitude,
            threshold: self.config.ae_amplitude_threshold_db,
            exceeded: post_features.amplitude >= self.config.ae_amplitude_threshold_db,
        });

        indicators.push(DamageIndicator {
            indicator_type: "post_strike_energy".to_string(),
            value: post_features.energy,
            threshold: self.config.ae_energy_threshold,
            exceeded: post_features.energy >= self.config.ae_energy_threshold,
        });

        indicators.push(DamageIndicator {
            indicator_type: "stroke_multiplicity".to_string(),
            value: strike.stroke_multiplicity as f64,
            threshold: 3.0,
            exceeded: strike.stroke_multiplicity >= 3,
        });

        indicators
    }

    fn estimate_attachment_section(
        &self,
        strike: &LightningStrike,
        post_features: &AEFeatures,
    ) -> String {
        if post_features.amplitude >= 95.0 || strike.current_amplitude_ka.abs() >= 80.0 {
            "tip".to_string()
        } else if post_features.amplitude >= 85.0 || strike.current_amplitude_ka.abs() >= 50.0 {
            "mid".to_string()
        } else {
            "root".to_string()
        }
    }

    fn estimate_attachment_position(
        &self,
        distance_km: f64,
        current_ka: f64,
    ) -> f64 {
        let current_factor = (current_ka.abs() / 100.0).min(1.0);
        let distance_factor = 1.0 - (distance_km / self.config.maximum_strike_distance_km).min(1.0);
        let position = 10.0 + current_factor * 8.0 + distance_factor * 2.0;
        position.min(20.0)
    }

    fn calculate_attachment_points(
        &self,
        strike: &LightningStrike,
        blade_id: &str,
        severity_level: u8,
    ) -> Vec<LightningAttachmentPoint> {
        let mut points = Vec::new();
        let num_points = match severity_level {
            4 => 3,
            3 => 2,
            2 => 1,
            _ => 0,
        };

        for i in 0..num_points {
            let section = match i {
                0 => "tip",
                1 => "mid",
                _ => "root",
            };

            let position_z = match section {
                "tip" => 18.0 + rand::random::<f64>() * 2.0,
                "mid" => 9.0 + rand::random::<f64>() * 2.0,
                _ => 1.0 + rand::random::<f64>() * 2.0,
            };

            let angle_offset = match blade_id {
                "A" => 0.0,
                "B" => 2.094,
                "C" => 4.188,
                _ => 0.0,
            };

            let radius = position_z * 0.15;
            let position_x = radius * angle_offset.cos();
            let position_y = radius * angle_offset.sin();

            points.push(LightningAttachmentPoint {
                turbine_id: strike.turbine_id.clone(),
                blade_id: blade_id.to_string(),
                section: section.to_string(),
                position_x,
                position_y,
                position_z,
                probability: 0.6 + rand::random::<f64>() * 0.35,
                severity_level,
            });
        }

        points
    }

    fn generate_recommendation(
        &self,
        severity_level: u8,
        probability: f64,
    ) -> String {
        match severity_level {
            4 => format!("紧急：雷击损伤概率{:.0}%，建议立即停机，安排无人机检查和详细无损检测", probability * 100.0),
            3 => format!("高优先级：雷击损伤概率{:.0}%，建议24小时内安排检查，考虑降载运行", probability * 100.0),
            2 => format!("中优先级：雷击损伤概率{:.0}%，建议纳入近期巡检计划，密切监测AE信号", probability * 100.0),
            1 => format!("低优先级：雷击损伤概率{:.0}%，建议常规监测，无需特殊处理", probability * 100.0),
            _ => "无损伤迹象，继续常规监测".to_string(),
        }
    }

    pub fn get_attachment_points(
        &self,
        turbine_id: &str,
        strike_id: &str,
    ) -> Vec<LightningAttachmentPoint> {
        let key = format!("{}:{}", turbine_id, strike_id);
        self.assessment_history.lock()
            .get(&key)
            .map(|r| r.attachment_points.clone())
            .unwrap_or_default()
    }

    pub fn get_recent_assessments(
        &self,
        turbine_id: Option<&str>,
        limit: usize,
    ) -> Vec<LightningDamageAssessment> {
        let mut assessments: Vec<LightningDamageAssessment> = self.assessment_history.lock()
            .values()
            .filter(|r| {
                turbine_id.map(|tid| r.assessment.turbine_id == tid).unwrap_or(true)
            })
            .map(|r| r.assessment.clone())
            .collect();

        assessments.sort_by(|a, b| b.assessment_time.cmp(&a.assessment_time));
        assessments.truncate(limit);
        assessments
    }

    pub async fn ingest_lightning_strike(
        &self,
        strike: LightningStrike,
    ) -> Option<LightningDamageAssessment> {
        self.assess_lightning_damage(strike).await
    }

    pub fn create_strike_id(&self) -> String {
        format!("LIGHTNING-{}-{}", Utc::now().format("%Y"), Uuid::new_v4().simple())
    }
}

pub async fn start_lightning_assessor(
    assessor: Arc<LightningAssessor>,
    mut shutdown_rx: tokio::sync::mpsc::Receiver<()>,
) {
    info!("雷击损伤评估服务已启动");

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("雷击损伤评估服务正在关闭");
                break;
            }
            _ = tokio::time::sleep(tokio::time::Duration::from_secs(300)) => {
                debug!("雷击评估服务运行正常");
            }
        }
    }

    info!("雷击损伤评估服务已关闭");
}
