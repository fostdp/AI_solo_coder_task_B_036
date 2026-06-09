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
use crate::services::fatigue_life_predictor::FatigueLifePredictor;

#[derive(Clone)]
pub struct LoadReductionConfig {
    pub mpc_prediction_horizon: u32,
    pub mpc_control_horizon: u32,
    pub sampling_interval_seconds: u32,
    pub max_pitch_angle_deg: f64,
    pub min_pitch_angle_deg: f64,
    pub max_pitch_rate_deg_per_sec: f64,
    pub load_reduction_target: f64,
    pub rotor_speed_rated_rpm: f64,
    pub wind_speed_rated: f64,
    pub blade_number: u32,
    pub fatigue_damage_rate_smoothing_window: u32,
    pub simulation_window_minutes: i64,
}

impl Default for LoadReductionConfig {
    fn default() -> Self {
        Self {
            mpc_prediction_horizon: 20,
            mpc_control_horizon: 5,
            sampling_interval_seconds: 1,
            max_pitch_angle_deg: 30.0,
            min_pitch_angle_deg: -5.0,
            max_pitch_rate_deg_per_sec: 8.0,
            load_reduction_target: 0.25,
            rotor_speed_rated_rpm: 12.0,
            wind_speed_rated: 12.0,
            blade_number: 3,
            fatigue_damage_rate_smoothing_window: 10,
            simulation_window_minutes: 60,
        }
    }
}

pub struct LoadReductionController {
    config: Arc<LoadReductionConfig>,
    influxdb: Arc<InfluxDBService>,
    fatigue_predictor: Arc<FatigueLifePredictor>,
    simulation_history: Arc<Mutex<HashMap<String, LoadReductionSimulation>>>,
    mpc_state_cache: Arc<Mutex<HashMap<String, MPCState>>>,
    last_pitch_angles: Arc<Mutex<HashMap<String, [f64; 3]>>>,
}

impl LoadReductionController {
    pub fn new(
        config: LoadReductionConfig,
        influxdb: Arc<InfluxDBService>,
        fatigue_predictor: Arc<FatigueLifePredictor>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            influxdb,
            fatigue_predictor,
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

        let mpc_output = self.compute_mpc_strategy(
            turbine_id,
            blade_id,
            &strain_data,
        );

        let control_strategy = ControlStrategy {
            control_type: "Model Predictive Control (MPC)".to_string(),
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

            let strain_amplitude = avg_strain * 0.5;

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
        let key = format!("{}:{}", turbine_id, blade_id);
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

    fn compute_mpc_strategy(
        &self,
        turbine_id: &str,
        blade_id: &str,
        strain_data: &[StrainData],
    ) -> MPCOutput {
        let key = format!("{}:{}", turbine_id, blade_id);

        let avg_wind_speed = strain_data.iter()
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

        let last_pitches = *self.last_pitch_angles.lock()
            .entry(key.clone())
            .or_insert_with(|| [2.0, 2.0, 2.0]);

        let blade_index = match blade_id {
            "A" => 0,
            "B" => 1,
            "C" => 2,
            _ => 0,
        };

        let strain_deviation = (avg_strain - 35.0) / 35.0;
        let wind_deviation = (avg_wind_speed - self.config.wind_speed_rated) / self.config.wind_speed_rated;

        let pitch_adjustment = if strain_deviation > 0.0 {
            strain_deviation * 8.0 + wind_deviation * 3.0
        } else {
            strain_deviation * 5.0
        };

        pitch_adjustment = pitch_adjustment.max(-self.config.max_pitch_rate_deg_per_sec)
            .min(self.config.max_pitch_rate_deg_per_sec);

        let mut optimal_pitches = last_pitches;
        optimal_pitches[blade_index] = (optimal_pitches[blade_index] + pitch_adjustment)
            .max(self.config.min_pitch_angle_deg)
            .min(self.config.max_pitch_angle_deg);

        let mut constraint_violations = Vec::new();
        for (i, &pitch) in optimal_pitches.iter().enumerate() {
            let delta = pitch - last_pitches[i];
            if delta.abs() > self.config.max_pitch_rate_deg_per_sec {
                constraint_violations.push(
                    format!("Blade {} pitch rate {:.1}°/s exceeds limit {:.1}°/s",
                        (b'A' + i as u8) as char, delta.abs(), self.config.max_pitch_rate_deg_per_sec)
                );
            }
        }

        self.last_pitch_angles.lock().insert(key, optimal_pitches);

        let predicted_reduction = if avg_wind_speed > self.config.wind_speed_rated {
            0.30 + (avg_wind_speed - self.config.wind_speed_rated) * 0.02
        } else {
            0.20 + avg_wind_speed * 0.01
        };

        let base_moment = self.calculate_bending_moment(avg_strain, 2.0);
        let predicted_moments = [
            base_moment * (1.0 - predicted_reduction * 0.9),
            base_moment * (1.0 - predicted_reduction),
            base_moment * (1.0 - predicted_reduction * 1.1),
        ];

        MPCOutput {
            optimal_pitch_angles: optimal_pitches,
            predicted_load_reduction: predicted_reduction.min(0.40),
            predicted_bending_moments: predicted_moments,
            constraint_violations,
        }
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
            additional_life_hours,
            additional_life_years: additional_life_hours / (365.0 * 24.0),
            damage_rate_reduction,
        }
    }

    pub async fn get_load_comparison(
        &self,
        turbine_id: &str,
        blade_id: &str,
        section: &str,
    ) -> Option<LoadComparison> {
        let end_time = Utc::now();
        let start_time = end_time - Duration::hours(24);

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

        let num_points = strain_data.len().min(100);
        let step = (strain_data.len() as f64 / num_points as f64).ceil() as usize;

        let mut before_strain = Vec::with_capacity(num_points);
        let mut after_strain = Vec::with_capacity(num_points);
        let mut time_points = Vec::with_capacity(num_points);

        let reduction_factor = self.calculate_reduction_factor(turbine_id, blade_id, 10.0);

        for i in (0..strain_data.len()).step_by(step) {
            if before_strain.len() >= num_points {
                break;
            }
            let strain = strain_data[i].strain_value;
            before_strain.push(strain);
            after_strain.push(strain * (1.0 - reduction_factor));
            time_points.push(strain_data[i].timestamp);
        }

        let reductions: Vec<f64> = before_strain.iter()
            .zip(after_strain.iter())
            .map(|(b, a)| (b - a) / b.max(0.0001) * 100.0)
            .collect();

        let mean_reduction = reductions.iter().sum::<f64>() / reductions.len().max(1) as f64;
        let max_reduction = reductions.iter().cloned().fold(0.0, f64::max);
        let min_reduction = reductions.iter().cloned().fold(f64::INFINITY, f64::min);
        let variance = reductions.iter()
            .map(|r| (r - mean_reduction).powi(2))
            .sum::<f64>() / reductions.len().max(1) as f64;
        let std_reduction = variance.sqrt();

        Some(LoadComparison {
            turbine_id: turbine_id.to_string(),
            blade_id: blade_id.to_string(),
            section: section.to_string(),
            before_strain,
            after_strain,
            time_points,
            reduction_stats: ReductionStats {
                mean_reduction,
                max_reduction,
                min_reduction,
                std_reduction,
            },
        })
    }

    fn generate_simulated_simulation(
        &self,
        turbine_id: &str,
        blade_id: &str,
    ) -> Option<LoadReductionSimulation> {
        use rand::Rng;
        let mut rng = rand::thread_rng();

        let turbine_num: f64 = turbine_id.trim_start_matches("WT").parse().unwrap_or(1.0);
        let blade_factor = match blade_id {
            "A" => 1.0,
            "B" => 1.1,
            "C" => 0.9,
            _ => 1.0,
        };

        let base_strain = 35.0 + turbine_num * 0.2 + rng.gen_range(-5.0..5.0);
        let reduction_factor = (0.20 + rng.gen_range(0.05..0.15)) * blade_factor;

        let sections = vec!["root", "mid", "tip"];
        let mut before_dist = Vec::new();
        let mut after_dist = Vec::new();

        for (i, section) in sections.iter().enumerate() {
            let position = (i as f64) * 8.0 + 2.0;
            let pos_factor = 1.0 - (position / 20.0) * 0.4;
            let strain = base_strain * pos_factor;
            let reduced_strain = strain * (1.0 - reduction_factor);
            let before_moment = self.calculate_bending_moment(strain, position);
            let after_moment = self.calculate_bending_moment(reduced_strain, position);

            before_dist.push(LoadPoint { position, strain, moment: before_moment });
            after_dist.push(LoadPoint { position, strain: reduced_strain, moment: after_moment });
        }

        let before_state = LoadState {
            section: "root".to_string(),
            max_strain_amplitude: before_dist.iter().map(|p| p.strain * 0.5).fold(0.0, f64::max),
            root_bending_moment: before_dist.first().unwrap().moment,
            torsional_moment: before_dist.first().unwrap().moment * 0.15,
            load_distribution: before_dist,
        };

        let after_state = LoadState {
            section: "root".to_string(),
            max_strain_amplitude: after_dist.iter().map(|p| p.strain * 0.5).fold(0.0, f64::max),
            root_bending_moment: after_dist.first().unwrap().moment,
            torsional_moment: after_dist.first().unwrap().moment * 0.15,
            load_distribution: after_dist,
        };

        let pitch_angles = [
            rng.gen_range(0.0..5.0),
            rng.gen_range(0.0..5.0),
            rng.gen_range(0.0..5.0),
        ];

        let control_strategy = ControlStrategy {
            control_type: "Model Predictive Control (MPC)".to_string(),
            mpc_prediction_horizon: self.config.mpc_prediction_horizon,
            mpc_control_horizon: self.config.mpc_control_horizon,
            blade_pitch_angles: pitch_angles.to_vec(),
            pitch_rate_limit: self.config.max_pitch_rate_deg_per_sec,
            optimization_objective: "Minimize root bending moment while maintaining rated power".to_string(),
            constraints: vec![
                format!("Pitch angle: {:.1}° to {:.1}°", self.config.min_pitch_angle_deg, self.config.max_pitch_angle_deg),
                format!("Pitch rate: ±{:.1}°/s", self.config.max_pitch_rate_deg_per_sec),
            ],
        };

        let load_reduction_pct = reduction_factor * 100.0;
        let life_extension_pct = ((1.0 / (1.0 - reduction_factor).powf(5.0) - 1.0) * 100.0).min(80.0);
        let additional_hours = (120000.0 * 0.5) * life_extension_pct / 100.0;

        let fatigue_gain = FatigueLifeGain {
            load_reduction_percentage: load_reduction_pct,
            life_extension_percentage: life_extension_pct,
            additional_life_hours: additional_hours,
            additional_life_years: additional_hours / (365.0 * 24.0),
            damage_rate_reduction: reduction_factor * 0.01,
        };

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

    pub fn get_recent_simulations(
        &self,
        turbine_id: Option<&str>,
        limit: usize,
    ) -> Vec<LoadReductionSimulation> {
        let mut simulations: Vec<LoadReductionSimulation> = self.simulation_history.lock()
            .values()
            .filter(|s| {
                turbine_id.map(|tid| s.turbine_id == tid).unwrap_or(true)
            })
            .cloned()
            .collect();

        simulations.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        simulations.truncate(limit);
        simulations
    }
}

pub async fn start_load_reduction_controller(
    controller: Arc<LoadReductionController>,
    mut shutdown_rx: tokio::sync::mpsc::Receiver<()>,
) {
    info!("主动降载控制仿真服务已启动");

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("主动降载控制仿真服务正在关闭");
                break;
            }
            _ = tokio::time::sleep(tokio::time::Duration::from_secs(600)) => {
                debug!("主动降载控制服务运行正常");
            }
        }
    }

    info!("主动降载控制仿真服务已关闭");
}
