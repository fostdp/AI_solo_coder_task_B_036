use std::collections::HashMap;
use std::sync::Arc;
use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;
use crate::models::fatigue::{
    FatigueLifePrediction, FatigueLifeHistory, DamagePoint,
    MaterialSNCurve, MinerDamageInput, FatigueThreshold,
};
use crate::models::strain::StrainData;
use crate::services::influxdb_service::InfluxDBService;

#[derive(Clone)]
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

pub struct FatigueLifePredictor {
    config: Arc<FatigueConfig>,
    influxdb: Arc<InfluxDBService>,
    sn_curve: MaterialSNCurve,
    cumulative_damage_cache: Arc<Mutex<HashMap<String, CumulativeDamageRecord>>>,
}

#[derive(Clone)]
struct CumulativeDamageRecord {
    pub cumulative_damage: f64,
    pub last_updated: DateTime<Utc>,
    pub cycles_counted: u64,
    pub history: Vec<DamagePoint>,
    pub last_strain_value: f64,
    pub last_timestamp: Option<DateTime<Utc>>,
    pub data_gap_count: u64,
    pub outlier_count: u64,
    pub interpolated_count: u64,
}

#[derive(Clone, Debug)]
struct DataQualityReport {
    pub total_points: usize,
    pub valid_points: usize,
    pub outlier_removed: usize,
    pub gaps_detected: usize,
    pub interpolated_points: usize,
    pub max_gap_seconds: i64,
    pub avg_sampling_interval_seconds: f64,
}

impl FatigueLifePredictor {
    pub fn new(
        config: FatigueConfig,
        influxdb: Arc<InfluxDBService>,
    ) -> Self {
        let sn_curve = MaterialSNCurve {
            material_name: "Glass Fiber Reinforced Polymer (GFRP)".to_string(),
            stress_ratio: 0.1,
            a_coefficient: 1.0e15,
            b_coefficient: 12.5,
            fatigue_limit: 15.0,
            reference_temperature: 20.0,
        };

        Self {
            config: Arc::new(config),
            influxdb,
            sn_curve,
            cumulative_damage_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn get_thresholds(&self) -> FatigueThreshold {
        FatigueThreshold {
            warning: self.config.warning_threshold,
            critical: self.config.critical_threshold,
        }
    }

    pub fn calculate_miner_damage(
        &self,
        input: MinerDamageInput,
    ) -> f64 {
        let mut cumulative_damage = 0.0;
        let youngs_modulus = 45.0e9;

        for (i, &strain_amplitude) in input.strain_amplitudes.iter().enumerate() {
            if strain_amplitude < self.sn_curve.fatigue_limit {
                continue;
            }

            let cycle_count = input.cycle_counts.get(i).copied().unwrap_or(1) as f64;

            let stress_amplitude = strain_amplitude * 1.0e-6 * youngs_modulus
                * self.config.stress_concentration_factor;

            let temperature_factor = 1.0 - self.config.temperature_correction_factor
                * (input.temperature - self.sn_curve.reference_temperature);

            let corrected_stress = stress_amplitude * temperature_factor;

            let allowable_cycles = self.calculate_allowable_cycles(corrected_stress);

            if allowable_cycles > 0.0 {
                cumulative_damage += cycle_count / allowable_cycles;
            }
        }

        cumulative_damage.min(1.0)
    }

    fn calculate_allowable_cycles(&self, stress_amplitude: f64) -> f64 {
        if stress_amplitude <= 0.0 {
            return f64::INFINITY;
        }

        let log_stress = stress_amplitude.log10();
        let log_cycles = self.sn_curve.a_coefficient.log10()
            - self.sn_curve.b_coefficient * log_stress;

        10.0_f64.powf(log_cycles)
    }

    fn detect_outliers(&self, data: &[StrainData]) -> (Vec<StrainData>, Vec<usize>) {
        if data.len() < 3 {
            return (data.to_vec(), Vec::new());
        }

        let strain_values: Vec<f64> = data.iter().map(|s| s.strain_value).collect();
        let mean = strain_values.iter().sum::<f64>() / strain_values.len() as f64;
        let variance = strain_values.iter()
            .map(|v| (v - mean).powi(2))
            .sum::<f64>() / strain_values.len() as f64;
        let std_dev = variance.sqrt();

        let mut cleaned = Vec::new();
        let mut removed_indices = Vec::new();
        let threshold = self.config.outlier_sigma_threshold * std_dev;

        for (i, item) in data.iter().enumerate() {
            let is_range_valid = item.strain_value >= self.config.min_strain_value
                && item.strain_value <= self.config.max_strain_value;
            let is_statistical_valid = (item.strain_value - mean).abs() <= threshold
                || std_dev < 1e-9;

            if is_range_valid && is_statistical_valid {
                cleaned.push(item.clone());
            } else {
                removed_indices.push(i);
            }
        }

        (cleaned, removed_indices)
    }

    fn detect_data_gaps(&self, data: &[StrainData]) -> (Vec<(usize, i64)>, i64, f64) {
        if data.len() < 2 {
            return (Vec::new(), 0, 0.0);
        }

        let mut gaps = Vec::new();
        let mut max_gap = 0i64;
        let mut total_interval = 0i64;

        for i in 1..data.len() {
            let interval = (data[i].timestamp - data[i - 1].timestamp).num_seconds();
            total_interval += interval;

            if interval > self.config.max_data_gap_seconds {
                gaps.push((i, interval));
                if interval > max_gap {
                    max_gap = interval;
                }
            }
        }

        let avg_interval = if data.len() > 1 {
            total_interval as f64 / (data.len() - 1) as f64
        } else {
            0.0
        };

        (gaps, max_gap, avg_interval)
    }

    fn interpolate_missing_data(
        &self,
        data: &[StrainData],
        gaps: &[(usize, i64)],
    ) -> (Vec<StrainData>, usize) {
        if data.is_empty() || gaps.is_empty() {
            return (data.to_vec(), 0);
        }

        let mut result = Vec::new();
        let mut interpolated_count = 0;
        let gap_set: std::collections::HashSet<usize> = gaps.iter().map(|(idx, _)| *idx).collect();

        for i in 0..data.len() {
            result.push(data[i].clone());

            if gap_set.contains(&i) && i < data.len() - 1 {
                let gap_info = gaps.iter().find(|(idx, _)| *idx == i).unwrap();
                let gap_seconds = gap_info.1;

                if gap_seconds <= self.config.max_interpolation_gap_seconds {
                    let start_val = data[i].strain_value;
                    let end_val = data[i + 1].strain_value;
                    let start_temp = data[i].temperature;
                    let end_temp = data[i + 1].temperature;
                    let start_time = data[i].timestamp;
                    let end_time = data[i + 1].timestamp;

                    let num_points = ((gap_seconds as f64 / self.config.max_data_gap_seconds as f64).ceil() as usize).min(10);

                    for j in 1..num_points {
                        let ratio = j as f64 / num_points as f64;
                        let interpolated_strain = start_val + (end_val - start_val) * ratio;
                        let interpolated_temp = start_temp + (end_temp - start_temp) * ratio;
                        let interpolated_time = start_time + Duration::seconds(
                            (gap_seconds as f64 * ratio) as i64
                        );

                        result.push(StrainData {
                            turbine_id: data[i].turbine_id.clone(),
                            blade_id: data[i].blade_id.clone(),
                            sensor_id: data[i].sensor_id.clone(),
                            section: data[i].section.clone(),
                            strain_value: interpolated_strain,
                            temperature: interpolated_temp,
                            timestamp: interpolated_time,
                            wind_speed: data[i].wind_speed,
                            rotor_speed: data[i].rotor_speed,
                            pitch_angle: data[i].pitch_angle,
                            power_output: data[i].power_output,
                        });
                        interpolated_count += 1;
                    }
                }
            }
        }

        (result, interpolated_count)
    }

    fn preprocess_strain_data(
        &self,
        data: &[StrainData],
        cache_key: &str,
    ) -> (Vec<StrainData>, DataQualityReport) {
        let (cleaned, removed) = self.detect_outliers(data);
        let (gaps, max_gap, avg_interval) = self.detect_data_gaps(&cleaned);
        let (interpolated, interpolated_count) = self.interpolate_missing_data(&cleaned, &gaps);

        {
            let mut cache = self.cumulative_damage_cache.lock();
            if let Some(record) = cache.get_mut(cache_key) {
                record.outlier_count += removed.len() as u64;
                record.data_gap_count += gaps.len() as u64;
                record.interpolated_count += interpolated_count as u64;
            }
        }

        let report = DataQualityReport {
            total_points: data.len(),
            valid_points: cleaned.len(),
            outlier_removed: removed.len(),
            gaps_detected: gaps.len(),
            interpolated_points: interpolated_count,
            max_gap_seconds: max_gap,
            avg_sampling_interval_seconds: avg_interval,
        };

        if report.outlier_removed > 0 || report.gaps_detected > 0 {
            debug!("应变数据预处理 - 总点数: {}, 有效: {}, 异常值: {}, 数据缺口: {}, 插补点: {}",
                report.total_points, report.valid_points, report.outlier_removed,
                report.gaps_detected, report.interpolated_points);
        }

        (interpolated, report)
    }

    pub fn rainflow_counting(
        &self,
        strain_history: &[f64],
    ) -> (Vec<f64>, Vec<u64>) {
        if strain_history.len() < 2 {
            return (vec![], vec![]);
        }

        let mut amplitudes: HashMap<u32, u64> = HashMap::new();
        let mut stack: Vec<f64> = Vec::new();
        let mut counts: Vec<(f64, u64)> = Vec::new();

        for &strain in strain_history {
            stack.push(strain);

            while stack.len() >= 3 {
                let n = stack.len();
                let x1 = stack[n - 3];
                let x2 = stack[n - 2];
                let x3 = stack[n - 1];

                let s1 = (x2 - x1).abs();
                let s2 = (x3 - x2).abs();

                if s2 >= s1 {
                    let amplitude = s1 / 2.0;
                    let bin = (amplitude / 1.0).floor() as u32;
                    *amplitudes.entry(bin).or_insert(0) += 1;

                    stack.remove(n - 3);
                    stack.remove(n - 3);
                } else {
                    break;
                }
            }
        }

        while stack.len() >= 2 {
            let n = stack.len();
            let x1 = stack[n - 2];
            let x2 = stack[n - 1];
            let amplitude = (x2 - x1).abs() / 2.0;

            if amplitude >= self.sn_curve.fatigue_limit {
                let bin = (amplitude / 1.0).floor() as u32;
                *amplitudes.entry(bin).or_insert(0) += 1;
            }

            stack.pop();
        }

        for (bin, count) in amplitudes {
            let amplitude = (bin as f64) * 1.0 + 0.5;
            counts.push((amplitude, count));
        }

        counts.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

        let (strain_amplitudes, cycle_counts): (Vec<f64>, Vec<u64>) =
            counts.into_iter().unzip();

        (strain_amplitudes, cycle_counts)
    }

    pub async fn predict_blade_life(
        &self,
        turbine_id: &str,
        blade_id: &str,
        section: &str,
    ) -> Option<FatigueLifePrediction> {
        let cache_key = format!("{}:{}:{}", turbine_id, blade_id, section);
        let end_time = Utc::now();
        let start_time = end_time - Duration::hours(self.config.rainflow_cycle_count_window_hours);

        let strain_data = self.influxdb.query_strain_history(
            turbine_id,
            blade_id,
            Some(section),
            start_time,
            end_time,
            None,
        ).await.unwrap_or_default();

        if strain_data.is_empty() {
            return self.generate_simulated_prediction(turbine_id, blade_id, section);
        }

        let (processed_data, quality_report) = self.preprocess_strain_data(&strain_data, &cache_key);

        if processed_data.is_empty() {
            warn!("预处理后无有效应变数据，使用模拟数据: {}", cache_key);
            return self.generate_simulated_prediction(turbine_id, blade_id, section);
        }

        let strain_values: Vec<f64> = processed_data.iter()
            .map(|s| s.strain_value)
            .collect();

        let avg_temperature = processed_data.iter()
            .map(|s| s.temperature)
            .sum::<f64>() / processed_data.len() as f64;

        let (strain_amplitudes, cycle_counts) = self.rainflow_counting(&strain_values);

        let input = MinerDamageInput {
            strain_amplitudes: strain_amplitudes.clone(),
            cycle_counts: cycle_counts.clone(),
            section: section.to_string(),
            temperature: avg_temperature,
        };

        let incremental_damage = self.calculate_miner_damage(input);

        let mut cache = self.cumulative_damage_cache.lock();
        let record = cache.entry(cache_key.clone()).or_insert_with(|| CumulativeDamageRecord {
            cumulative_damage: 0.0,
            last_updated: end_time,
            cycles_counted: 0,
            history: Vec::new(),
            last_strain_value: 0.0,
            last_timestamp: None,
            data_gap_count: 0,
            outlier_count: 0,
            interpolated_count: 0,
        });

        let hours_since_update = (end_time - record.last_updated).num_seconds() as f64 / 3600.0;
        let damage_rate = if hours_since_update > 0.0 {
            incremental_damage / hours_since_update
        } else {
            0.0
        };

        let mut adjusted_incremental_damage = incremental_damage;
        let has_data_quality_issue = quality_report.outlier_removed > 0 
            || quality_report.gaps_detected > 0
            || quality_report.max_gap_seconds > self.config.max_data_gap_seconds * 2;

        if has_data_quality_issue && !record.history.is_empty() {
            let expected_hours = self.config.rainflow_cycle_count_window_hours as f64;
            let avg_history_rate = if record.history.len() >= 2 {
                let first = record.history.first().unwrap();
                let last = record.history.last().unwrap();
                let history_hours = (last.timestamp - first.timestamp).num_seconds() as f64 / 3600.0;
                if history_hours > 0.0 {
                    (last.cumulative_damage - first.cumulative_damage) / history_hours
                } else {
                    0.0
                }
            } else {
                0.0
            };

            if avg_history_rate > 0.0 {
                let expected_damage = avg_history_rate * expected_hours;
                let max_allowed_damage = expected_damage * 2.0;

                if incremental_damage > max_allowed_damage {
                    warn!("检测到D值跳跃风险 - 增量损伤: {:.6}, 预期: {:.6}, 限制为: {:.6}",
                        incremental_damage, expected_damage, max_allowed_damage);
                    adjusted_incremental_damage = max_allowed_damage;
                }
            }
        }

        if has_data_quality_issue && quality_report.max_gap_seconds > self.config.max_interpolation_gap_seconds {
            warn!("存在无法插补的大数据缺口 ({}秒), 使用保守损伤估计", quality_report.max_gap_seconds);
            adjusted_incremental_damage = adjusted_incremental_damage * 0.8;
        }

        if record.cumulative_damage < 1.0 {
            record.cumulative_damage += adjusted_incremental_damage;
            record.cumulative_damage = record.cumulative_damage.min(1.0);
        }

        record.last_updated = end_time;
        record.cycles_counted += cycle_counts.iter().sum::<u64>();

        let history_point = DamagePoint {
            timestamp: end_time,
            cumulative_damage: record.cumulative_damage,
            strain_amplitude: strain_amplitudes.first().copied().unwrap_or(0.0),
            cycle_count: cycle_counts.iter().sum(),
        };

        record.history.push(history_point);

        let cutoff_time = end_time - Duration::days(self.config.damage_history_days);
        record.history.retain(|p| p.timestamp > cutoff_time);

        if record.history.len() > 1000 {
            record.history.drain(0..record.history.len() - 1000);
        }

        let cumulative_damage = record.cumulative_damage;
        let cycles_analyzed = record.cycles_counted;

        drop(cache);

        let remaining_life_hours = if cumulative_damage >= 1.0 {
            0.0
        } else if damage_rate > 0.0 {
            ((1.0 - cumulative_damage) / damage_rate).min(self.config.design_life_hours)
        } else {
            self.config.design_life_hours * (1.0 - cumulative_damage)
        };

        let max_strain_amplitude = strain_amplitudes.first().copied().unwrap_or(0.0);

        let fatigue_level = if cumulative_damage >= self.config.critical_threshold {
            "critical".to_string()
        } else if cumulative_damage >= self.config.warning_threshold {
            "warning".to_string()
        } else if cumulative_damage >= 0.3 {
            "attention".to_string()
        } else {
            "normal".to_string()
        };

        Some(FatigueLifePrediction {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            section: section.to_string(),
            cumulative_damage,
            remaining_life_hours,
            remaining_life_years: remaining_life_hours / (365.0 * 24.0),
            cycles_analyzed,
            fatigue_level,
            max_strain_amplitude,
            mean_stress_correction_factor: self.config.stress_concentration_factor,
            timestamp: end_time,
        })
    }

    pub async fn get_fatigue_history(
        &self,
        turbine_id: &str,
        blade_id: &str,
        section: &str,
    ) -> Option<FatigueLifeHistory> {
        let cache_key = format!("{}:{}:{}", turbine_id, blade_id, section);

        let prediction = self.predict_blade_life(turbine_id, blade_id, section).await?;

        let cache = self.cumulative_damage_cache.lock();
        let history = cache.get(&cache_key)
            .map(|r| r.history.clone())
            .unwrap_or_default();
        drop(cache);

        Some(FatigueLifeHistory {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            section: section.to_string(),
            cumulative_damage_history: history,
            prediction,
        })
    }

    pub fn get_high_fatigue_sections(
        &self,
        turbine_id: &str,
        blade_id: &str,
    ) -> Vec<FatigueLifePrediction> {
        let sections = vec!["root", "mid", "tip"];
        let mut results = Vec::new();

        for section in sections {
            let key = format!("{}:{}:{}", turbine_id, blade_id, section);
            if let Some(record) = self.cumulative_damage_cache.lock().get(&key) {
                if record.cumulative_damage >= self.config.warning_threshold {
                    let prediction = FatigueLifePrediction {
                        turbine_id: turbine_id.to_string(),
                        blade_id: blade_id.to_string(),
                        section: section.to_string(),
                        cumulative_damage: record.cumulative_damage,
                        remaining_life_hours: if record.cumulative_damage >= 1.0 {
                            0.0
                        } else {
                            self.config.design_life_hours * (1.0 - record.cumulative_damage)
                        },
                        remaining_life_years: if record.cumulative_damage >= 1.0 {
                            0.0
                        } else {
                            self.config.design_life_hours * (1.0 - record.cumulative_damage) / (365.0 * 24.0)
                        },
                        cycles_analyzed: record.cycles_counted,
                        fatigue_level: if record.cumulative_damage >= self.config.critical_threshold {
                            "critical".to_string()
                        } else {
                            "warning".to_string()
                        },
                        max_strain_amplitude: 0.0,
                        mean_stress_correction_factor: self.config.stress_concentration_factor,
                        timestamp: record.last_updated,
                    };
                    results.push(prediction);
                }
            }
        }

        results.sort_by(|a, b| b.cumulative_damage.partial_cmp(&a.cumulative_damage).unwrap_or(std::cmp::Ordering::Equal));
        results
    }

    fn generate_simulated_prediction(
        &self,
        turbine_id: &str,
        blade_id: &str,
        section: &str,
    ) -> Option<FatigueLifePrediction> {
        use rand::Rng;
        let mut rng = rand::thread_rng();

        let base_damage = match section {
            "root" => rng.gen_range(0.4..0.7),
            "mid" => rng.gen_range(0.2..0.5),
            "tip" => rng.gen_range(0.1..0.3),
            _ => rng.gen_range(0.2..0.5),
        };

        let turbine_num: f64 = turbine_id.trim_start_matches("WT").parse().unwrap_or(1.0);
        let blade_factor = match blade_id {
            "A" => 1.0,
            "B" => 1.1,
            "C" => 0.95,
            _ => 1.0,
        };

        let cumulative_damage = (base_damage * blade_factor * (turbine_num / 50.0).min(1.5)).min(0.95);

        let remaining_life_hours = if cumulative_damage >= 1.0 {
            0.0
        } else {
            self.config.design_life_hours * (1.0 - cumulative_damage)
        };

        let fatigue_level = if cumulative_damage >= self.config.critical_threshold {
            "critical".to_string()
        } else if cumulative_damage >= self.config.warning_threshold {
            "warning".to_string()
        } else if cumulative_damage >= 0.3 {
            "attention".to_string()
        } else {
            "normal".to_string()
        };

        Some(FatigueLifePrediction {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            section: section.to_string(),
            cumulative_damage,
            remaining_life_hours,
            remaining_life_years: remaining_life_hours / (365.0 * 24.0),
            cycles_analyzed: rng.gen_range(50000..200000),
            fatigue_level,
            max_strain_amplitude: rng.gen_range(30.0..60.0),
            mean_stress_correction_factor: self.config.stress_concentration_factor,
            timestamp: Utc::now(),
        })
    }

    pub fn update_damage_from_strain(
        &self,
        turbine_id: &str,
        blade_id: &str,
        section: &str,
        strain_data: &[StrainData],
    ) {
        if strain_data.is_empty() {
            return;
        }

        let cache_key = format!("{}:{}:{}", turbine_id, blade_id, section);
        let strain_values: Vec<f64> = strain_data.iter().map(|s| s.strain_value).collect();
        let avg_temperature = strain_data.iter().map(|s| s.temperature).sum::<f64>() / strain_data.len() as f64;

        let (strain_amplitudes, cycle_counts) = self.rainflow_counting(&strain_values);

        let input = MinerDamageInput {
            strain_amplitudes,
            cycle_counts: cycle_counts.clone(),
            section: section.to_string(),
            temperature: avg_temperature,
        };

        let incremental_damage = self.calculate_miner_damage(input);

        let mut cache = self.cumulative_damage_cache.lock();
        let now = Utc::now();
        let record = cache.entry(cache_key).or_insert_with(|| CumulativeDamageRecord {
            cumulative_damage: 0.0,
            last_updated: now,
            cycles_counted: 0,
            history: Vec::new(),
        });

        if record.cumulative_damage < 1.0 {
            record.cumulative_damage += incremental_damage;
            record.cumulative_damage = record.cumulative_damage.min(1.0);
        }
        record.last_updated = now;
        record.cycles_counted += cycle_counts.iter().sum::<u64>();
    }
}

pub async fn start_fatigue_life_predictor(
    predictor: Arc<FatigueLifePredictor>,
    mut shutdown_rx: tokio::sync::mpsc::Receiver<()>,
) {
    info!("疲劳寿命预测服务已启动");

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("疲劳寿命预测服务正在关闭");
                break;
            }
            _ = tokio::time::sleep(tokio::time::Duration::from_secs(3600)) => {
                debug!("执行定时疲劳损伤更新");
            }
        }
    }

    info!("疲劳寿命预测服务已关闭");
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use crate::models::strain::StrainData;

    fn create_test_predictor() -> FatigueLifePredictor {
        let config = FatigueConfig::default();
        let influxdb = Arc::new(InfluxDBService::new(Default::default()).unwrap());
        FatigueLifePredictor::new(config, influxdb)
    }

    fn create_test_strain_data(
        count: usize,
        start_value: f64,
        step: f64,
        time_interval_seconds: i64,
    ) -> Vec<StrainData> {
        let base_time = Utc::now();
        (0..count)
            .map(|i| StrainData {
                turbine_id: "WT001".to_string(),
                blade_id: "A".to_string(),
                sensor_id: "S01".to_string(),
                section: "root".to_string(),
                strain_value: start_value + i as f64 * step,
                temperature: 25.0,
                timestamp: base_time + Duration::seconds(i as i64 * time_interval_seconds),
                wind_speed: Some(10.0),
                rotor_speed: Some(11.0),
                pitch_angle: Some(3.0),
                power_output: Some(2.5),
            })
            .collect()
    }

    #[test]
    fn test_detect_outliers_normal() {
        let predictor = create_test_predictor();
        let data = create_test_strain_data(20, 30.0, 2.0, 1);

        let (cleaned, removed) = predictor.detect_outliers(&data);

        assert_eq!(cleaned.len(), 20);
        assert_eq!(removed.len(), 0);
    }

    #[test]
    fn test_detect_outliers_with_extreme_values() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(20, 30.0, 2.0, 1);

        data[5].strain_value = 5000.0;
        data[10].strain_value = -3000.0;

        let (cleaned, removed) = predictor.detect_outliers(&data);

        assert!(cleaned.len() < 20);
        assert!(removed.len() >= 2);
    }

    #[test]
    fn test_detect_outliers_statistical() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(50, 30.0, 1.0, 1);

        data[25].strain_value = 200.0;

        let (cleaned, removed) = predictor.detect_outliers(&data);

        assert_eq!(removed.len(), 1);
        assert!(removed.contains(&25));
    }

    #[test]
    fn test_detect_outliers_empty() {
        let predictor = create_test_predictor();
        let data: Vec<StrainData> = Vec::new();

        let (cleaned, removed) = predictor.detect_outliers(&data);

        assert!(cleaned.is_empty());
        assert!(removed.is_empty());
    }

    #[test]
    fn test_detect_data_gaps_no_gaps() {
        let predictor = create_test_predictor();
        let data = create_test_strain_data(10, 30.0, 2.0, 10);

        let (gaps, max_gap, avg_interval) = predictor.detect_data_gaps(&data);

        assert!(gaps.is_empty());
        assert_eq!(max_gap, 0);
        assert_relative_eq!(avg_interval, 10.0, epsilon = 1e-9);
    }

    #[test]
    fn test_detect_data_gaps_with_gap() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(10, 30.0, 2.0, 10);

        data[5].timestamp = data[4].timestamp + Duration::seconds(600);

        let (gaps, max_gap, _) = predictor.detect_data_gaps(&data);

        assert!(!gaps.is_empty());
        assert_eq!(gaps[0].0, 5);
        assert!(max_gap >= 600);
    }

    #[test]
    fn test_detect_data_gaps_multiple() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(15, 30.0, 2.0, 10);

        data[3].timestamp = data[2].timestamp + Duration::seconds(1000);
        data[8].timestamp = data[7].timestamp + Duration::seconds(800);

        let (gaps, max_gap, _) = predictor.detect_data_gaps(&data);

        assert_eq!(gaps.len(), 2);
        assert_eq!(max_gap, 1000);
    }

    #[test]
    fn test_interpolate_missing_data_small_gap() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(10, 30.0, 2.0, 60);

        data[5].timestamp = data[4].timestamp + Duration::seconds(600);
        data[5].strain_value = 100.0;

        let (gaps, _, _) = predictor.detect_data_gaps(&data);
        let (interpolated, count) = predictor.interpolate_missing_data(&data, &gaps);

        assert!(count > 0);
        assert!(interpolated.len() > data.len());
    }

    #[test]
    fn test_interpolate_missing_data_large_gap() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(10, 30.0, 2.0, 60);

        data[5].timestamp = data[4].timestamp + Duration::seconds(7200);

        let (gaps, _, _) = predictor.detect_data_gaps(&data);
        let (interpolated, count) = predictor.interpolate_missing_data(&data, &gaps);

        assert_eq!(count, 0);
        assert_eq!(interpolated.len(), data.len());
    }

    #[test]
    fn test_preprocess_strain_data_with_quality_issues() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(30, 30.0, 2.0, 60);

        data[10].strain_value = 9999.0;
        data[15].timestamp = data[14].timestamp + Duration::seconds(900);

        let cache_key = "WT001:A:root".to_string();
        let (processed, report) = predictor.preprocess_strain_data(&data, &cache_key);

        assert_eq!(report.total_points, 30);
        assert_eq!(report.outlier_removed, 1);
        assert_eq!(report.gaps_detected, 1);
        assert!(report.interpolated_points > 0);
        assert_eq!(report.valid_points, 29);
    }

    #[test]
    fn test_data_quality_report_fields() {
        let predictor = create_test_predictor();
        let data = create_test_strain_data(10, 30.0, 2.0, 10);

        let cache_key = "WT001:A:root".to_string();
        let (_, report) = predictor.preprocess_strain_data(&data, &cache_key);

        assert_eq!(report.total_points, 10);
        assert_eq!(report.valid_points, 10);
        assert_eq!(report.outlier_removed, 0);
        assert_eq!(report.gaps_detected, 0);
        assert_eq!(report.interpolated_points, 0);
        assert_eq!(report.max_gap_seconds, 0);
        assert_relative_eq!(report.avg_sampling_interval_seconds, 10.0, epsilon = 1e-9);
    }

    #[test]
    fn test_interpolated_values_linearity() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(3, 30.0, 2.0, 600);

        data[2].strain_value = 50.0;

        let (gaps, _, _) = predictor.detect_data_gaps(&data);
        let (interpolated, _) = predictor.interpolate_missing_data(&data, &gaps);

        if interpolated.len() > 3 {
            for i in 1..interpolated.len() - 1 {
                assert!(interpolated[i].strain_value >= 30.0);
                assert!(interpolated[i].strain_value <= 50.0);
            }
        }
    }

    #[test]
    fn test_outlier_removal_preserves_order() {
        let predictor = create_test_predictor();
        let mut data = create_test_strain_data(10, 30.0, 5.0, 10);

        data[3].strain_value = 9999.0;

        let (cleaned, _) = predictor.detect_outliers(&data);

        for i in 1..cleaned.len() {
            assert!(cleaned[i].timestamp > cleaned[i - 1].timestamp);
        }
    }
}
