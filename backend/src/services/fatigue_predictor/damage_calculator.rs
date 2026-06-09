use std::collections::HashMap;
use std::sync::Arc;
use parking_lot::Mutex;
use chrono::{DateTime, Duration, Utc};
use tracing::{warn, debug, info};
use crate::models::strain::StrainData;
use super::config::FatigueConfig;
use super::types::{MinerInput, MaterialSNCurve, CumulativeDamageRecord, DataQualityReport};

pub struct DamageCalculator {
    config: Arc<FatigueConfig>,
    sn_curve: MaterialSNCurve,
    damage_cache: Arc<Mutex<HashMap<String, CumulativeDamageRecord>>>,
}

impl DamageCalculator {
    pub fn new(config: FatigueConfig) -> Self {
        Self {
            config: Arc::new(config),
            sn_curve: MaterialSNCurve::default(),
            damage_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn calculate_miner_damage(&self, input: MinerInput) -> f64 {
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

    pub fn rainflow_counting(&self, strain_history: &[f64]) -> (Vec<f64>, Vec<u64>) {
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

    pub fn detect_outliers(&self, data: &[StrainData]) -> (Vec<StrainData>, Vec<usize>) {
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

    pub fn detect_data_gaps(&self, data: &[StrainData]) -> (Vec<(usize, i64)>, i64, f64) {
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

    pub fn interpolate_missing_data(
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

    pub fn preprocess_strain_data(
        &self,
        data: &[StrainData],
        cache_key: &str,
    ) -> (Vec<StrainData>, DataQualityReport) {
        let (cleaned, removed) = self.detect_outliers(data);
        let (gaps, max_gap, avg_interval) = self.detect_data_gaps(&cleaned);
        let (interpolated, interpolated_count) = self.interpolate_missing_data(&cleaned, &gaps);

        {
            let mut cache = self.damage_cache.lock();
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

    pub fn get_or_create_record(&self, key: &str) -> CumulativeDamageRecord {
        let mut cache = self.damage_cache.lock();
        cache.get(key).cloned().unwrap_or_default()
    }

    pub fn update_damage_record(
        &self,
        key: &str,
        incremental_damage: f64,
        cycles: u64,
        timestamp: DateTime<Utc>,
        quality_issue: bool,
    ) -> f64 {
        let mut cache = self.damage_cache.lock();
        let record = cache.entry(key.to_string()).or_insert_with(|| CumulativeDamageRecord::default());

        let mut adjusted_damage = incremental_damage;

        if quality_issue && !record.history.is_empty() {
            if record.history.len() >= 2 {
                let first = record.history.first().unwrap();
                let last = record.history.last().unwrap();
                let history_hours = (last.timestamp - first.timestamp).num_seconds() as f64 / 3600.0;
                if history_hours > 0.0 {
                    let avg_rate = (last.cumulative_damage - first.cumulative_damage) / history_hours;
                    let expected = avg_rate * self.config.rainflow_cycle_count_window_hours as f64;
                    let max_allowed = expected * 2.0;

                    if incremental_damage > max_allowed {
                        warn!("D值跳跃保护 - 增量: {:.6}, 预期: {:.6}, 限制: {:.6}",
                            incremental_damage, expected, max_allowed);
                        adjusted_damage = max_allowed;
                    }
                }
            }
        }

        if record.cumulative_damage < 1.0 {
            record.cumulative_damage += adjusted_damage;
            record.cumulative_damage = record.cumulative_damage.min(1.0);
        }

        record.last_updated = timestamp;
        record.cycles_counted += cycles;

        drop(cache);
        adjusted_damage
    }

    pub fn update_history(&self, key: &str, point: crate::models::fatigue::DamagePoint) {
        let mut cache = self.damage_cache.lock();
        if let Some(record) = cache.get_mut(key) {
            record.history.push(point);

            let cutoff = Utc::now() - Duration::days(self.config.damage_history_days);
            record.history.retain(|p| p.timestamp > cutoff);

            if record.history.len() > 1000 {
                record.history.drain(0..record.history.len() - 1000);
            }
        }
    }

    pub fn get_damage_cache(&self) -> Arc<Mutex<HashMap<String, CumulativeDamageRecord>>> {
        self.damage_cache.clone()
    }
}

impl Default for DamageCalculator {
    fn default() -> Self {
        Self::new(FatigueConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use crate::models::strain::StrainData;

    fn create_test_calculator() -> DamageCalculator {
        DamageCalculator::new(FatigueConfig::default())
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
    fn test_calculate_miner_damage_basic() {
        let calculator = create_test_calculator();
        
        let input = MinerInput {
            strain_amplitudes: vec![50.0, 100.0],
            cycle_counts: vec![1000, 500],
            section: "root".to_string(),
            temperature: 25.0,
        };

        let damage = calculator.calculate_miner_damage(input);
        
        assert!(damage > 0.0);
        assert!(damage <= 1.0);
    }

    #[test]
    fn test_calculate_miner_damage_below_fatigue_limit() {
        let calculator = create_test_calculator();
        
        let input = MinerInput {
            strain_amplitudes: vec![5.0, 10.0],
            cycle_counts: vec![1000000, 500000],
            section: "root".to_string(),
            temperature: 25.0,
        };

        let damage = calculator.calculate_miner_damage(input);
        
        assert_relative_eq!(damage, 0.0, epsilon = 1e-9);
    }

    #[test]
    fn test_calculate_miner_damage_empty() {
        let calculator = create_test_calculator();
        
        let input = MinerInput {
            strain_amplitudes: vec![],
            cycle_counts: vec![],
            section: "root".to_string(),
            temperature: 25.0,
        };

        let damage = calculator.calculate_miner_damage(input);
        
        assert_relative_eq!(damage, 0.0, epsilon = 1e-9);
    }

    #[test]
    fn test_rainflow_counting_simple() {
        let calculator = create_test_calculator();
        
        let strain_history = vec![0.0, 50.0, 0.0, -50.0, 0.0];
        let (amplitudes, counts) = calculator.rainflow_counting(&strain_history);
        
        assert!(!amplitudes.is_empty());
        assert_eq!(amplitudes.len(), counts.len());
    }

    #[test]
    fn test_rainflow_counting_empty() {
        let calculator = create_test_calculator();
        
        let strain_history = vec![];
        let (amplitudes, counts) = calculator.rainflow_counting(&strain_history);
        
        assert!(amplitudes.is_empty());
        assert!(counts.is_empty());
    }

    #[test]
    fn test_detect_outliers_normal() {
        let calculator = create_test_calculator();
        let data = create_test_strain_data(20, 30.0, 2.0, 1);

        let (cleaned, removed) = calculator.detect_outliers(&data);

        assert_eq!(cleaned.len(), 20);
        assert_eq!(removed.len(), 0);
    }

    #[test]
    fn test_detect_outliers_with_extreme_values() {
        let calculator = create_test_calculator();
        let mut data = create_test_strain_data(20, 30.0, 2.0, 1);

        data[5].strain_value = 5000.0;
        data[10].strain_value = -3000.0;

        let (cleaned, removed) = calculator.detect_outliers(&data);

        assert!(cleaned.len() < 20);
        assert!(removed.len() >= 2);
    }

    #[test]
    fn test_detect_data_gaps_no_gaps() {
        let calculator = create_test_calculator();
        let data = create_test_strain_data(10, 30.0, 2.0, 10);

        let (gaps, max_gap, avg_interval) = calculator.detect_data_gaps(&data);

        assert!(gaps.is_empty());
        assert_eq!(max_gap, 0);
        assert_relative_eq!(avg_interval, 10.0, epsilon = 1e-9);
    }

    #[test]
    fn test_detect_data_gaps_with_gap() {
        let calculator = create_test_calculator();
        let mut data = create_test_strain_data(10, 30.0, 2.0, 10);

        data[5].timestamp = data[4].timestamp + Duration::seconds(600);

        let (gaps, max_gap, _) = calculator.detect_data_gaps(&data);

        assert!(!gaps.is_empty());
        assert_eq!(gaps[0].0, 5);
        assert!(max_gap >= 600);
    }

    #[test]
    fn test_interpolate_missing_data() {
        let calculator = create_test_calculator();
        let data = create_test_strain_data(5, 30.0, 10.0, 10);
        let gaps = vec![(2, 30)];

        let (interpolated, count) = calculator.interpolate_missing_data(&data, &gaps);

        assert!(interpolated.len() > data.len());
        assert!(count > 0);
    }

    #[test]
    fn test_preprocess_strain_data_full_pipeline() {
        let calculator = create_test_calculator();
        let mut data = create_test_strain_data(30, 30.0, 2.0, 10);
        
        data[10].strain_value = 5000.0;
        data[20].timestamp = data[19].timestamp + Duration::seconds(200);

        let (processed, report) = calculator.preprocess_strain_data(&data, "test_key");

        assert!(!processed.is_empty());
        assert_eq!(report.total_points, 30);
        assert_eq!(report.outlier_removed, 1);
        assert!(report.gaps_detected >= 1);
    }

    #[test]
    fn test_update_damage_record_basic() {
        let calculator = create_test_calculator();
        let key = "test_turbine:test_blade:root";
        
        let adjusted = calculator.update_damage_record(
            key,
            0.01,
            1000,
            Utc::now(),
            false,
        );

        assert_relative_eq!(adjusted, 0.01, epsilon = 1e-9);
        
        let record = calculator.get_or_create_record(key);
        assert_relative_eq!(record.cumulative_damage, 0.01, epsilon = 1e-9);
    }

    #[test]
    fn test_update_damage_record_damage_jump_protection() {
        let calculator = create_test_calculator();
        let key = "test_turbine:test_blade:root";
        
        let now = Utc::now();
        for i in 0..5 {
            calculator.update_damage_record(
                key,
                0.01,
                1000,
                now - Duration::hours((4 - i) as i64),
                false,
            );
        }
        
        let adjusted = calculator.update_damage_record(
            key,
            0.5,
            1000,
            now,
            true,
        );

        assert!(adjusted < 0.5);
        assert!(adjusted > 0.0);
    }

    #[test]
    fn test_update_damage_record_capped_at_one() {
        let calculator = create_test_calculator();
        let key = "test_turbine:test_blade:root";
        
        calculator.update_damage_record(key, 0.8, 1000, Utc::now(), false);
        let adjusted = calculator.update_damage_record(key, 0.5, 1000, Utc::now(), false);
        
        let record = calculator.get_or_create_record(key);
        assert!(record.cumulative_damage <= 1.0);
    }
}
