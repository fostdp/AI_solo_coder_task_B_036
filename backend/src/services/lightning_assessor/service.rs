use std::collections::HashMap;
use std::sync::Arc;
use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;
use tracing::{info, warn, debug};
use uuid::Uuid;
use tokio::sync::mpsc::Sender;
use crate::models::lightning::{
    LightningStrike, LightningDamageAssessment, DamageIndicator,
    LightningAttachmentPoint, AEMutationSignal, AEFeatures,
};
use crate::models::ae::AEEvent;
use crate::services::influxdb_service::InfluxDBService;
use super::config::LightningConfig;
use super::types::{LightningAssessmentRecord, StrikeCluster, SeparatedAESignal, LightningEventMessage};

pub struct LightningAssessor {
    config: Arc<LightningConfig>,
    influxdb: Arc<InfluxDBService>,
    event_sender: Option<Sender<LightningEventMessage>>,
    assessment_history: Arc<Mutex<HashMap<String, LightningAssessmentRecord>>>,
    last_assessment: Arc<Mutex<HashMap<String, DateTime<Utc>>>>,
    pending_strikes: Arc<Mutex<HashMap<String, Vec<LightningStrike>>>>,
}

impl LightningAssessor {
    pub fn new(
        config: LightningConfig,
        influxdb: Arc<InfluxDBService>,
        event_sender: Sender<LightningEventMessage>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            influxdb,
            event_sender: Some(event_sender),
            assessment_history: Arc::new(Mutex::new(HashMap::new())),
            last_assessment: Arc::new(Mutex::new(HashMap::new())),
            pending_strikes: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn is_within_monitoring_radius(&self, strike: &LightningStrike) -> bool {
        strike.distance_to_turbine <= self.config.detection_radius_km
    }

    pub fn cluster_strikes(&self, strikes: &[LightningStrike]) -> Vec<StrikeCluster> {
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

    pub fn separate_ae_signals(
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

    pub fn resolve_signal_overlap(&self, signals: &mut [SeparatedAESignal]) {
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

    pub async fn assess_single_strike_with_separated_signal(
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
            indicator_type: "distance_to_turbine".to_string(),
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
            indicator_type: "ae_peak_amplitude".to_string(),
            value: post_features.amplitude,
            threshold: self.config.ae_amplitude_threshold_db,
            exceeded: post_features.amplitude >= self.config.ae_amplitude_threshold_db,
        });

        indicators
    }

    fn estimate_attachment_section(&self, _strike: &LightningStrike, post_features: &AEFeatures) -> String {
        if post_features.amplitude >= 95.0 {
            "tip".to_string()
        } else if post_features.amplitude >= 85.0 {
            "mid".to_string()
        } else {
            "root".to_string()
        }
    }

    fn estimate_attachment_position(&self, distance: f64, current: f64) -> (f64, f64) {
        let normalized_distance = (distance / self.config.maximum_strike_distance_km).min(1.0);
        let position = 1.0 - normalized_distance;
        let spread = (current.abs() / self.config.critical_current_ka).min(1.0) * 0.3;
        (position, spread)
    }

    fn calculate_attachment_points(
        &self,
        strike: &LightningStrike,
        blade_id: &str,
        severity: u8,
    ) -> Vec<LightningAttachmentPoint> {
        use rand::Rng;
        let mut rng = rand::thread_rng();

        let num_points = match severity {
            4 => 3,
            3 => 2,
            2 => 1,
            _ => 0,
        };

        (0..num_points).map(|i| LightningAttachmentPoint {
            strike_id: strike.strike_id.clone(),
            turbine_id: strike.turbine_id.clone(),
            blade_id: blade_id.to_string(),
            position_along_blade: rng.gen_range(0.6..0.95),
            lateral_offset: rng.gen_range(-0.1..0.1),
            probability: if severity >= 3 { 0.8 + rng.gen_range(0.0..0.2) } else { 0.5 + rng.gen_range(0.0..0.3) },
            confidence: 0.7 + rng.gen_range(0.0..0.3),
            index: i,
        }).collect()
    }

    fn generate_recommendation(&self, severity: u8, probability: f64) -> String {
        match severity {
            4 => format!("紧急停机并立即安排检查，损伤概率{:.1}%", probability * 100.0),
            3 => format!("建议24小时内安排目视检查，损伤概率{:.1}%", probability * 100.0),
            2 => format!("建议纳入下次检修计划，损伤概率{:.1}%", probability * 100.0),
            1 => "持续监测，无需立即处理".to_string(),
            _ => "正常运行".to_string(),
        }
    }

    pub fn create_strike_id(&self) -> String {
        format!("STRK-{}", Uuid::new_v4())
    }

    fn create_assessment_id(&self) -> String {
        format!("ASSESS-{}", Uuid::new_v4())
    }

    pub fn get_recent_assessments(
        &self,
        turbine_id: Option<&str>,
        limit: usize,
    ) -> Vec<LightningDamageAssessment> {
        let history = self.assessment_history.lock();
        let mut assessments: Vec<LightningDamageAssessment> = history.values()
            .filter(|r| turbine_id.map(|t| r.assessment.turbine_id == t).unwrap_or(true))
            .map(|r| r.assessment.clone())
            .collect();

        assessments.sort_by(|a, b| b.assessed_at.cmp(&a.assessed_at));
        assessments.truncate(limit);
        assessments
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

    pub async fn get_lightning_history(
        &self,
        turbine_id: &str,
        blade_id: &str,
        hours: i64,
    ) -> Vec<LightningDamageAssessment> {
        let start_time = Utc::now() - Duration::hours(hours);
        let history = self.assessment_history.lock();
        history.values()
            .filter(|r| r.assessment.turbine_id == turbine_id && r.assessment.blade_id == blade_id && r.assessed_at >= start_time)
            .map(|r| r.assessment.clone())
            .collect()
    }

    pub async fn ingest_lightning_strike(
        &self,
        strike: LightningStrike,
    ) -> Option<LightningDamageAssessment> {
        if let Some(sender) = &self.event_sender {
            let (respond_to, response_rx) = tokio::sync::oneshot::channel();
            let msg = LightningEventMessage::IngestStrike {
                strike: strike.clone(),
                ae_events: Vec::new(),
                respond_to: Some(respond_to),
            };
            let _ = sender.send(msg).await;
            if let Ok(Some(assessment)) = response_rx.await {
                return Some(assessment);
            }
        }
        self.assess_lightning_damage(strike).await
    }

    pub async fn assess_lightning_damage_by_id(
        &self,
        turbine_id: &str,
        blade_id: &str,
        strike_id: Option<&str>,
    ) -> Option<LightningDamageAssessment> {
        if let Some(strike_id) = strike_id {
            let key = format!("{}:{}", turbine_id, strike_id);
            let history = self.assessment_history.lock();
            return history.get(&key).map(|r| r.assessment.clone());
        }
        None
    }
}

impl Clone for LightningAssessor {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            influxdb: self.influxdb.clone(),
            event_sender: None,
            assessment_history: self.assessment_history.clone(),
            last_assessment: self.last_assessment.clone(),
            pending_strikes: self.pending_strikes.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use crate::models::lightning::LightningStrike;
    use crate::models::ae::AEEvent;

    fn create_test_strike(
        strike_id: &str,
        distance: f64,
        current: f64,
        time_offset_minutes: i64,
    ) -> LightningStrike {
        LightningStrike {
            strike_id: strike_id.to_string(),
            turbine_id: "WT001".to_string(),
            longitude: 116.0,
            latitude: 40.0,
            distance_to_turbine: distance,
            current_amplitude_ka: current,
            polarity: "negative".to_string(),
            rise_time_us: 1.5,
            stroke_multiplicity: 3,
            timestamp: Utc::now() + Duration::minutes(time_offset_minutes),
        }
    }

    fn create_test_ae_event(
        amplitude: f64,
        time_offset_seconds: i64,
    ) -> AEEvent {
        AEEvent {
            turbine_id: "WT001".to_string(),
            blade_id: "A".to_string(),
            sensor_id: "AE01".to_string(),
            timestamp: Utc::now() + Duration::seconds(time_offset_seconds),
            amplitude,
            energy: 1000.0,
            frequency_peak: 150.0,
            counts: 50,
            duration: 0.1,
            rise_time: 0.01,
            signal_strength: 80.0,
        }
    }

    #[test]
    fn test_is_within_monitoring_radius() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let strike_near = create_test_strike("STRK-001", 2.0, -50.0, 0);
        let strike_far = create_test_strike("STRK-002", 15.0, -50.0, 0);

        assert!(assessor.is_within_monitoring_radius(&strike_near));
        assert!(!assessor.is_within_monitoring_radius(&strike_far));
    }

    #[test]
    fn test_cluster_strikes_single() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let strikes = vec![create_test_strike("STRK-001", 2.0, -50.0, 0)];
        let clusters = assessor.cluster_strikes(&strikes);

        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].strikes.len(), 1);
    }

    #[test]
    fn test_cluster_strikes_multiple_same_cluster() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let strikes = vec![
            create_test_strike("STRK-001", 2.0, -50.0, 0),
            create_test_strike("STRK-002", 2.5, -40.0, 5),
            create_test_strike("STRK-003", 3.0, -30.0, 8),
        ];
        let clusters = assessor.cluster_strikes(&strikes);

        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].strikes.len(), 3);
    }

    #[test]
    fn test_cluster_strikes_multiple_clusters() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let strikes = vec![
            create_test_strike("STRK-001", 2.0, -50.0, 0),
            create_test_strike("STRK-002", 2.5, -40.0, 5),
            create_test_strike("STRK-003", 2.0, -50.0, 60),
            create_test_strike("STRK-004", 2.5, -40.0, 65),
        ];
        let clusters = assessor.cluster_strikes(&strikes);

        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters[0].strikes.len(), 2);
        assert_eq!(clusters[1].strikes.len(), 2);
    }

    #[test]
    fn test_cluster_strikes_empty() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let strikes = vec![];
        let clusters = assessor.cluster_strikes(&strikes);

        assert!(clusters.is_empty());
    }

    #[test]
    fn test_separate_ae_signals_basic() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let cluster = StrikeCluster {
            cluster_id: "CLUSTER-001".to_string(),
            strikes: vec![
                create_test_strike("STRK-001", 2.0, -50.0, 0),
                create_test_strike("STRK-002", 2.5, -40.0, 5),
            ],
            start_time: Utc::now(),
            end_time: Utc::now() + Duration::minutes(10),
        };

        let ae_events = vec![
            create_test_ae_event(95.0, 1),
            create_test_ae_event(85.0, 6),
        ];

        let separated = assessor.separate_ae_signals(&ae_events, &cluster);

        assert_eq!(separated.len(), 2);
    }

    #[test]
    fn test_separate_ae_signals_empty() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let cluster = StrikeCluster {
            cluster_id: "CLUSTER-001".to_string(),
            strikes: vec![create_test_strike("STRK-001", 2.0, -50.0, 0)],
            start_time: Utc::now(),
            end_time: Utc::now() + Duration::minutes(10),
        };

        let separated = assessor.separate_ae_signals(&[], &cluster);

        assert!(separated.is_empty());
    }

    #[test]
    fn test_calculate_damage_probability_low_current() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let strike = create_test_strike("STRK-001", 2.0, -10.0, 0);
        let mutation = AEMutationSignal {
            turbine_id: "WT001".to_string(),
            blade_id: "A".to_string(),
            pre_strike_features: AEFeatures {
                amplitude: 60.0,
                energy: 500.0,
                frequency_peak: 100.0,
                counts: 20,
                timestamp: Utc::now(),
            },
            post_strike_features: AEFeatures {
                amplitude: 65.0,
                energy: 600.0,
                frequency_peak: 105.0,
                counts: 25,
                timestamp: Utc::now(),
            },
            mutation_ratio: 1.1,
        };
        let post_features = AEFeatures {
            amplitude: 65.0,
            energy: 600.0,
            frequency_peak: 105.0,
            counts: 25,
            timestamp: Utc::now(),
        };

        let (probability, severity) = assessor.calculate_damage_probability(
            &strike, &mutation, &post_features
        );

        assert!(probability < 0.5);
        assert!(severity <= 2);
    }

    #[test]
    fn test_calculate_damage_probability_high_current() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let strike = create_test_strike("STRK-001", 1.0, -150.0, 0);
        let mutation = AEMutationSignal {
            turbine_id: "WT001".to_string(),
            blade_id: "A".to_string(),
            pre_strike_features: AEFeatures {
                amplitude: 60.0,
                energy: 500.0,
                frequency_peak: 100.0,
                counts: 20,
                timestamp: Utc::now(),
            },
            post_strike_features: AEFeatures {
                amplitude: 98.0,
                energy: 5000.0,
                frequency_peak: 200.0,
                counts: 200,
                timestamp: Utc::now(),
            },
            mutation_ratio: 5.0,
        };
        let post_features = AEFeatures {
            amplitude: 98.0,
            energy: 5000.0,
            frequency_peak: 200.0,
            counts: 200,
            timestamp: Utc::now(),
        };

        let (probability, severity) = assessor.calculate_damage_probability(
            &strike, &mutation, &post_features
        );

        assert!(probability >= 0.7);
        assert!(severity >= 3);
    }

    #[test]
    fn test_estimate_attachment_section_tip() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let strike = create_test_strike("STRK-001", 2.0, -50.0, 0);
        let post_features = AEFeatures {
            amplitude: 98.0,
            energy: 5000.0,
            frequency_peak: 200.0,
            counts: 200,
            timestamp: Utc::now(),
        };

        let section = assessor.estimate_attachment_section(&strike, &post_features);
        assert_eq!(section, "tip");
    }

    #[test]
    fn test_estimate_attachment_position() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let (position, spread) = assessor.estimate_attachment_position(2.0, 100.0);

        assert!(position > 0.0 && position < 1.0);
        assert!(spread > 0.0 && spread <= 0.3);
    }

    #[test]
    fn test_create_strike_id_format() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let id = assessor.create_strike_id();
        assert!(id.starts_with("STRK-"));
        assert!(id.len() > "STRK-".len());
    }

    #[test]
    fn test_get_recent_assessments_empty() {
        let config = LightningConfig::default();
        let (tx, _) = tokio::sync::mpsc::channel(10);
        let assessor = LightningAssessor::new(
            config,
            Arc::new(InfluxDBService::new(Default::default()).unwrap()),
            tx,
        );

        let assessments = assessor.get_recent_assessments(None, 10);
        assert!(assessments.is_empty());
    }
}
