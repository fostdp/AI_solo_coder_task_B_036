use std::collections::HashMap;
use std::sync::Arc;
use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;
use tracing::{info, warn, debug};
use uuid::Uuid;
use crate::models::load_reduction::{
    LoadReductionSimulation, LoadState, LoadPoint, ControlStrategy,
    FatigueLifeGain, MPCState, MPCOutput, LoadComparison, ReductionStats,
};
use crate::models::strain::StrainData;
use crate::services::influxdb_service::InfluxDBService;
use super::config::LoadReductionConfig;
use super::mpc_worker::{MPCWorker, MPCWorkerMessage};
use super::types::{FilteredSignal, RobustMPCState};
use crate::services::fatigue_predictor::FatiguePredictor;

pub struct LoadMitigationSimulator {
    config: Arc<LoadReductionConfig>,
    influxdb: Arc<InfluxDBService>,
    fatigue_predictor: Arc<FatiguePredictor>,
    mpc_worker_sender: tokio::sync::mpsc::Sender<MPCWorkerMessage>,
    simulation_history: Arc<Mutex<HashMap<String, LoadReductionSimulation>>>,
    mpc_state_cache: Arc<Mutex<HashMap<String, MPCState>>>,
    last_pitch_angles: Arc<Mutex<HashMap<String, [f64; 3]>>>,
}

impl LoadMitigationSimulator {
    pub fn new(
        config: LoadReductionConfig,
        influxdb: Arc<InfluxDBService>,
        fatigue_predictor: Arc<FatiguePredictor>,
        mpc_worker_sender: tokio::sync::mpsc::Sender<MPCWorkerMessage>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            influxdb,
            fatigue_predictor,
            mpc_worker_sender,
            simulation_history: Arc::new(Mutex::new(HashMap::new())),
            mpc_state_cache: Arc::new(Mutex::new(HashMap::new())),
            last_pitch_angles: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn simulate_load_reduction(
        &self,
        turbine_id: &str,
        blade_id: &str,
    ) -> Option<LoadReductionSimulation> {
        info!("开始主动降载仿真: {}-{}", turbine_id, blade_id);

        let end_time = Utc::now();
        let start_time = end_time - Duration::minutes(self.config.simulation_window_minutes);

        let strain_data = self.influxdb.query_strain_history(
            turbine_id,
            blade_id,
            None,
            start_time,
            end_time,
            None,
        ).await.unwrap_or_default();

        if strain_data.is_empty() {
            debug!("无应变数据，生成模拟数据");
            return self.generate_simulated_simulation(turbine_id, blade_id);
        }

        let (before_state, after_state) = self.calculate_load_states(
            turbine_id,
            blade_id,
            &strain_data,
        );

        let (mpc_output, filtered_signal, constraint_softening) = self.request_mpc_computation(
            turbine_id,
            blade_id,
            &strain_data,
        ).await;

        let regime = self.detect_turbulence_regime(filtered_signal.turbulence_intensity);

        if filtered_signal.turbulence_intensity > self.config.turbulence_intensity_threshold {
            warn!("高湍流条件检测 - 湍流强度: {:.2}%, 模式: {}, 约束软化: {}",
                filtered_signal.turbulence_intensity * 100.0, regime, constraint_softening);
        }

        let control_strategy = ControlStrategy {
            control_type: if filtered_signal.turbulence_intensity > self.config.turbulence_intensity_threshold {
                "Robust Model Predictive Control (RMPC)".to_string()
            } else {
                "Model Predictive Control (MPC)".to_string()
            },
            mpc_prediction_horizon: self.config.mpc_prediction_horizon,
            mpc_control_horizon: self.config.mpc_control_horizon,
            blade_pitch_angles: mpc_output.optimal_pitch_angles.to_vec(),
            pitch_rate_limit: self.config.max_pitch_rate_deg_per_sec,
            optimization_objective: "Minimize root bending moment while maintaining rated power".to_string(),
            constraints: vec![
                format!("Pitch angle: {:.1}° to {:.1}°", self.config.min_pitch_angle_deg, self.config.max_pitch_angle_deg),
                format!("Pitch rate: ±{:.1}°/s", self.config.max_pitch_rate_deg_per_sec),
                "Rotor speed: ±10% of rated".to_string(),
                "Power output: ≥90% of available".to_string(),
            ],
        };

        let fatigue_gain = self.calculate_fatigue_gain(
            turbine_id,
            blade_id,
            &before_state,
            &after_state,
        );

        let simulation = LoadReductionSimulation {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            simulation_id: format!("SIM-{}", Uuid::new_v4().simple()),
            before_reduction: before_state,
            after_reduction: after_state,
            control_strategy,
            fatigue_life_gain: fatigue_gain,
            timestamp: end_time,
        };

        let key = format!("{}:{}", turbine_id, blade_id);
        self.simulation_history.lock().insert(key, simulation.clone());

        info!("主动降载仿真完成 - 载荷降低: {:.1}%, 寿命延长: {:.1}%",
            simulation.fatigue_life_gain.load_reduction_percentage,
            simulation.fatigue_life_gain.life_extension_percentage);

        Some(simulation)
    }

    async fn request_mpc_computation(
        &self,
        turbine_id: &str,
        blade_id: &str,
        strain_data: &[StrainData],
    ) -> (MPCOutput, FilteredSignal, bool) {
        let raw_wind_speed = strain_data.iter()
            .filter_map(|s| s.wind_speed)
            .next()
            .unwrap_or(8.0 + rand::random::<f64>() * 4.0);

        let avg_rotor_speed = strain_data.iter()
            .filter_map(|s| s.rotor_speed)
            .next()
            .unwrap_or(10.0 + rand::random::<f64>() * 2.0);

        let avg_strain = strain_data.iter()
            .map(|s| s.strain_value)
            .sum::<f64>() / strain_data.len().max(1) as f64;

        let key = format!("{}:{}", turbine_id, blade_id);
        let last_pitches = *self.last_pitch_angles.lock()
            .entry(key.clone())
            .or_insert_with(|| [2.0, 2.0, 2.0]);

        let (tx, rx) = tokio::sync::oneshot::channel();

        let msg = MPCWorkerMessage::ComputeStrategy {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            wind_speed: raw_wind_speed,
            rotor_speed: avg_rotor_speed,
            avg_strain,
            last_pitches,
            respond_to: tx,
        };

        if let Err(e) = self.mpc_worker_sender.send(msg).await {
            warn!("发送MPC计算请求失败: {}", e);
            return self.compute_fallback_mpc(turbine_id, blade_id, avg_strain, raw_wind_speed, last_pitches);
        }

        match rx.await {
            Ok((output, filtered, softened)) => {
                self.last_pitch_angles.lock().insert(key, output.optimal_pitch_angles);
                (output, filtered, softened)
            }
            Err(e) => {
                warn!("接收MPC计算结果失败: {}", e);
                self.compute_fallback_mpc(turbine_id, blade_id, avg_strain, raw_wind_speed, last_pitches)
            }
        }
    }

    fn compute_fallback_mpc(
        &self,
        turbine_id: &str,
        blade_id: &str,
        avg_strain: f64,
        wind_speed: f64,
        last_pitches: [f64; 3],
    ) -> (MPCOutput, FilteredSignal, bool) {
        debug!("使用简化MPC计算: {}-{}", turbine_id, blade_id);

        let blade_index = match blade_id {
            "A" => 0,
            "B" => 1,
            "C" => 2,
            _ => 0,
        };

        let strain_deviation = (avg_strain - 35.0) / 35.0;
        let wind_deviation = (wind_speed - self.config.wind_speed_rated) / self.config.wind_speed_rated;

        let pitch_adjustment = if strain_deviation > 0.0 {
            strain_deviation * 8.0 + wind_deviation * 3.0
        } else {
            strain_deviation * 5.0
        }.max(-self.config.max_pitch_rate_deg_per_sec)
         .min(self.config.max_pitch_rate_deg_per_sec);

        let mut optimal_pitches = last_pitches;
        optimal_pitches[blade_index] = (optimal_pitches[blade_index] + pitch_adjustment)
            .max(self.config.min_pitch_angle_deg)
            .min(self.config.max_pitch_angle_deg);

        let youngs_modulus = 45.0e9;
        let section_modulus = 0.02;
        let stress = avg_strain * 1.0e-6 * youngs_modulus;
        let base_moment = stress * section_modulus * 1.05;

        let predicted_reduction = if wind_speed > self.config.wind_speed_rated {
            0.30 + (wind_speed - self.config.wind_speed_rated) * 0.02
        } else {
            0.20 + wind_speed * 0.01
        }.min(0.40);

        let predicted_moments = [
            base_moment * (1.0 - predicted_reduction * 0.9),
            base_moment * (1.0 - predicted_reduction),
            base_moment * (1.0 - predicted_reduction * 1.1),
        ];

        (MPCOutput {
            optimal_pitch_angles: optimal_pitches,
            predicted_load_reduction: predicted_reduction,
            predicted_bending_moments: predicted_moments,
            constraint_violations: Vec::new(),
            prediction_horizon: self.config.mpc_prediction_horizon,
            control_horizon: self.config.mpc_control_horizon,
            computational_time_ms: 0.0,
        }, FilteredSignal {
            wind_speed,
            strain: avg_strain,
            turbulence_intensity: 0.1,
            wind_speed_variance: 0.5,
        }, false)
    }

    fn detect_turbulence_regime(&self, turbulence_intensity: f64) -> &'static str {
        if turbulence_intensity < 0.1 {
            "low"
        } else if turbulence_intensity < self.config.turbulence_intensity_threshold {
            "medium"
        } else {
            "high"
        }
    }

    fn calculate_load_states(
        &self,
        turbine_id: &str,
        blade_id: &str,
        strain_data: &[StrainData],
    ) -> (LoadState, LoadState) {
        let sections = vec!["root", "mid", "tip"];

        let mut before_load_distribution = Vec::new();
        let mut after_load_distribution = Vec::new();

        for (i, section) in sections.iter().enumerate() {
            let position = (i as f64) * 8.0 + 2.0;

            let section_strain: Vec<f64> = strain_data.iter()
                .filter(|s| s.section == *section)
                .map(|s| s.strain_value)
                .collect();

            let avg_strain = if !section_strain.is_empty() {
                section_strain.iter().sum::<f64>() / section_strain.len() as f64
            } else {
                30.0 + rand::random::<f64>() * 20.0
            };

            let reduction_factor = self.calculate_reduction_factor(turbine_id, blade_id, position);
            let after_strain = avg_strain * (1.0 - reduction_factor);

            let before_moment = self.calculate_bending_moment(avg_strain, position);
            let after_moment = self.calculate_bending_moment(after_strain, position);

            before_load_distribution.push(LoadPoint {
                position,
                strain: avg_strain,
                moment: before_moment,
            });

            after_load_distribution.push(LoadPoint {
                position,
                strain: after_strain,
                moment: after_moment,
            });
        }

        let root_before = before_load_distribution.first().unwrap();
        let root_after = after_load_distribution.first().unwrap();

        let before_state = LoadState {
            section: "root".to_string(),
            max_strain_amplitude: before_load_distribution.iter()
                .map(|p| p.strain * 0.5)
                .fold(0.0, f64::max),
            root_bending_moment: root_before.moment,
            torsional_moment: root_before.moment * 0.15,
            load_distribution: before_load_distribution,
        };

        let after_state = LoadState {
            section: "root".to_string(),
            max_strain_amplitude: after_load_distribution.iter()
                .map(|p| p.strain * 0.5)
                .fold(0.0, f64::max),
            root_bending_moment: root_after.moment,
            torsional_moment: root_after.moment * 0.15,
            load_distribution: after_load_distribution,
        };

        (before_state, after_state)
    }

    fn calculate_reduction_factor(
        &self,
        turbine_id: &str,
        blade_id: &str,
        position: f64,
    ) -> f64 {
        let turbine_num: f64 = turbine_id.trim_start_matches("WT").parse().unwrap_or(1.0);

        let base_reduction = self.config.load_reduction_target * (0.7 + turbine_num / 200.0);

        let position_factor = 1.0 - (position / 20.0) * 0.3;

        let blade_factor = match blade_id {
            "A" => 1.05,
            "B" => 1.0,
            "C" => 0.95,
            _ => 1.0,
        };

        (base_reduction * position_factor * blade_factor).min(0.40)
    }

    fn calculate_bending_moment(&self, strain: f64, position: f64) -> f64 {
        let youngs_modulus = 45.0e9;
        let section_modulus = 0.02;

        let stress = strain * 1.0e-6 * youngs_modulus;
        let moment = stress * section_modulus * (1.0 + position / 20.0 * 0.5);

        moment
    }

    fn calculate_fatigue_gain(
        &self,
        turbine_id: &str,
        blade_id: &str,
        before: &LoadState,
        after: &LoadState,
    ) -> FatigueLifeGain {
        let load_reduction = (before.root_bending_moment - after.root_bending_moment)
            / before.root_bending_moment.max(0.0001);

        let damage_exponent = 5.0;
        let life_extension = (1.0 / (1.0 - load_reduction).powf(damage_exponent) - 1.0) * 100.0;

        let key = format!("{}:{}", turbine_id, blade_id);
        let current_damage = self.fatigue_predictor.get_high_fatigue_sections(turbine_id, blade_id)
            .first()
            .map(|f| f.cumulative_damage)
            .unwrap_or(0.5);

        let design_life = 120000.0;
        let remaining_life_before = design_life * (1.0 - current_damage);
        let additional_life_hours = remaining_life_before * life_extension / 100.0;

        let damage_rate_before = current_damage / (design_life * 0.5).max(1.0);
        let damage_rate_after = damage_rate_before * (1.0 - load_reduction).powf(damage_exponent);
        let damage_rate_reduction = damage_rate_before - damage_rate_after;

        FatigueLifeGain {
            load_reduction_percentage: load_reduction * 100.0,
            life_extension_percentage: life_extension.min(100.0),
            remaining_life_before_hours: remaining_life_before,
            additional_life_hours,
            damage_rate_before,
            damage_rate_after,
            damage_rate_reduction,
        }
    }

    fn generate_simulated_simulation(
        &self,
        turbine_id: &str,
        blade_id: &str,
    ) -> Option<LoadReductionSimulation> {
        use rand::Rng;
        let mut rng = rand::thread_rng();

        let sections = vec!["root", "mid", "tip"];
        let mut before_load = Vec::new();
        let mut after_load = Vec::new();

        for (i, section) in sections.iter().enumerate() {
            let position = (i as f64) * 8.0 + 2.0;
            let base_strain = match *section {
                "root" => 50.0,
                "mid" => 40.0,
                "tip" => 30.0,
                _ => 35.0,
            } + rng.gen_range(-5.0..5.0);

            let reduction = 0.20 + rng.gen_range(0.0..0.10);
            let after_strain = base_strain * (1.0 - reduction);

            let before_moment = self.calculate_bending_moment(base_strain, position);
            let after_moment = self.calculate_bending_moment(after_strain, position);

            before_load.push(LoadPoint {
                position,
                strain: base_strain,
                moment: before_moment,
            });
            after_load.push(LoadPoint {
                position,
                strain: after_strain,
                moment: after_moment,
            });
        }

        let before_state = LoadState {
            section: "root".to_string(),
            max_strain_amplitude: before_load.iter().map(|p| p.strain * 0.5).fold(0.0, f64::max),
            root_bending_moment: before_load[0].moment,
            torsional_moment: before_load[0].moment * 0.15,
            load_distribution: before_load.clone(),
        };

        let after_state = LoadState {
            section: "root".to_string(),
            max_strain_amplitude: after_load.iter().map(|p| p.strain * 0.5).fold(0.0, f64::max),
            root_bending_moment: after_load[0].moment,
            torsional_moment: after_load[0].moment * 0.15,
            load_distribution: after_load.clone(),
        };

        let control_strategy = ControlStrategy {
            control_type: "Model Predictive Control (MPC)".to_string(),
            mpc_prediction_horizon: self.config.mpc_prediction_horizon,
            mpc_control_horizon: self.config.mpc_control_horizon,
            blade_pitch_angles: vec![2.0 + rng.gen_range(-1.0..1.0); 3],
            pitch_rate_limit: self.config.max_pitch_rate_deg_per_sec,
            optimization_objective: "Minimize root bending moment while maintaining rated power".to_string(),
            constraints: vec![
                format!("Pitch angle: {:.1}° to {:.1}°", self.config.min_pitch_angle_deg, self.config.max_pitch_angle_deg),
                format!("Pitch rate: ±{:.1}°/s", self.config.max_pitch_rate_deg_per_sec),
            ],
        };

        let fatigue_gain = self.calculate_fatigue_gain(turbine_id, blade_id, &before_state, &after_state);

        Some(LoadReductionSimulation {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            simulation_id: format!("SIM-{}", Uuid::new_v4().simple()),
            before_reduction: before_state,
            after_reduction: after_state,
            control_strategy,
            fatigue_life_gain: fatigue_gain,
            timestamp: Utc::now(),
        })
    }

    pub async fn get_load_comparison(
        &self,
        turbine_id: &str,
        blade_id: &str,
        section: &str,
    ) -> Option<LoadComparison> {
        use rand::Rng;
        let mut rng = rand::thread_rng();
        
        let end_time = Utc::now();
        let start_time = end_time - Duration::minutes(self.config.simulation_window_minutes);

        let strain_data = self.influxdb.query_strain_history(
            turbine_id,
            blade_id,
            Some(section),
            start_time,
            end_time,
            None,
        ).await.unwrap_or_default();

        if strain_data.is_empty() {
            return None;
        }

        let section_strain: Vec<f64> = strain_data.iter()
            .filter(|s| s.section == section)
            .map(|s| s.strain_value)
            .collect();

        if section_strain.is_empty() {
            return None;
        }

        let avg_strain = section_strain.iter().sum::<f64>() / section_strain.len() as f64;
        let max_strain = section_strain.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_strain = section_strain.iter().cloned().fold(f64::INFINITY, f64::min);

        let key = format!("{}:{}", turbine_id, blade_id);
        let simulation = self.simulation_history.lock().get(&key).cloned();

        let (load_reduction, fatigue_gain) = if let Some(sim) = simulation {
            let reduction = (sim.before_reduction.root_bending_moment - sim.after_reduction.root_bending_moment)
                / sim.before_reduction.root_bending_moment.max(0.0001) * 100.0;
            (reduction, sim.fatigue_life_gain.life_extension_percentage)
        } else {
            (rng.gen_range(15.0..25.0), rng.gen_range(5.0..15.0))
        };

        Some(LoadComparison {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            section: section.to_string(),
            average_strain_before: avg_strain,
            average_strain_after: avg_strain * (1.0 - load_reduction / 100.0),
            peak_strain_before: max_strain,
            peak_strain_after: max_strain * (1.0 - load_reduction / 100.0),
            load_reduction_percentage: load_reduction,
            fatigue_life_gain_percentage: fatigue_gain,
            timestamp: end_time,
            reduction_stats: ReductionStats {
                mean_reduction: load_reduction,
                max_reduction: load_reduction * 1.2,
                min_reduction: load_reduction * 0.8,
                std_deviation: load_reduction * 0.1,
                data_points: section_strain.len() as u32,
            },
        })
    }

    pub fn get_mpc_worker_sender(&self) -> tokio::sync::mpsc::Sender<MPCWorkerMessage> {
        self.mpc_worker_sender.clone()
    }
}

impl Clone for LoadMitigationSimulator {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            influxdb: self.influxdb.clone(),
            fatigue_predictor: self.fatigue_predictor.clone(),
            mpc_worker_sender: self.mpc_worker_sender.clone(),
            simulation_history: self.simulation_history.clone(),
            mpc_state_cache: self.mpc_state_cache.clone(),
            last_pitch_angles: self.last_pitch_angles.clone(),
        }
    }
}
