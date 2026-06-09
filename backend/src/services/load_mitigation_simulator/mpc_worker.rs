use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::Mutex;
use tracing::{info, debug, warn};
use uuid::Uuid;
use crate::models::load_reduction::MPCOutput;
use super::config::LoadReductionConfig;
use super::types::{FilteredSignal, RobustMPCState, MPCWorkerMessage, MPCComputationResult};

pub struct MPCWorker {
    config: Arc<LoadReductionConfig>,
    receiver: Arc<Mutex<Receiver<MPCWorkerMessage>>>,
    mpc_sender: Sender<MPCWorkerMessage>,
    state_cache: Arc<Mutex<HashMap<String, RobustMPCState>>>,
    computation_history: Arc<Mutex<Vec<MPCComputationResult>>>,
}

impl MPCWorker {
    pub fn new(
        config: LoadReductionConfig,
        receiver: Receiver<MPCWorkerMessage>,
        sender: Sender<MPCWorkerMessage>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            receiver: Arc::new(Mutex::new(receiver)),
            mpc_sender: sender,
            state_cache: Arc::new(Mutex::new(HashMap::new())),
            computation_history: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn filter_input_signals(
        &self,
        key: &str,
        raw_wind_speed: f64,
        raw_strain: f64,
    ) -> FilteredSignal {
        let mut state_cache = self.state_cache.blocking_lock();
        let state = state_cache.entry(key.to_string()).or_insert_with(|| RobustMPCState {
            filtered_wind_speed: raw_wind_speed,
            filtered_strain: raw_strain,
            wind_speed_history: vec![raw_wind_speed],
            strain_history: vec![raw_strain],
            last_pitch_commands: Vec::new(),
            constraint_violations: 0,
            active_constraint_softening: false,
        });

        state.filtered_wind_speed = self.config.wind_speed_filter_alpha * raw_wind_speed
            + (1.0 - self.config.wind_speed_filter_alpha) * state.filtered_wind_speed;

        state.filtered_strain = self.config.strain_filter_alpha * raw_strain
            + (1.0 - self.config.strain_filter_alpha) * state.filtered_strain;

        state.wind_speed_history.push(raw_wind_speed);
        state.strain_history.push(raw_strain);

        let max_history = self.config.mpc_prediction_horizon as usize * 2;
        if state.wind_speed_history.len() > max_history {
            state.wind_speed_history.drain(0..state.wind_speed_history.len() - max_history);
        }
        if state.strain_history.len() > max_history {
            state.strain_history.drain(0..state.strain_history.len() - max_history);
        }

        let wind_speed_mean = state.wind_speed_history.iter()
            .sum::<f64>() / state.wind_speed_history.len() as f64;
        let wind_speed_variance = state.wind_speed_history.iter()
            .map(|v| (v - wind_speed_mean).powi(2))
            .sum::<f64>() / state.wind_speed_history.len() as f64;
        let turbulence_intensity = if wind_speed_mean > 0.0 {
            wind_speed_variance.sqrt() / wind_speed_mean
        } else {
            0.0
        };

        FilteredSignal {
            wind_speed: state.filtered_wind_speed,
            strain: state.filtered_strain,
            turbulence_intensity,
            wind_speed_variance,
        }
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

    fn apply_robust_control_adjustment(
        &self,
        key: &str,
        pitch_adjustment: f64,
        turbulence_intensity: f64,
    ) -> (f64, bool) {
        let regime = self.detect_turbulence_regime(turbulence_intensity);
        let mut adjusted = pitch_adjustment;
        let mut softened = false;

        let adjusted = match regime {
            "high" => {
                let adjusted = pitch_adjustment * (1.0 - self.config.robust_control_gain);
                debug!("高湍流模式 - 控制增益已衰减，调整量: {:.2}° -> {:.2}°",
                    pitch_adjustment, adjusted);
                adjusted
            }
            "medium" => {
                pitch_adjustment * (1.0 - self.config.robust_control_gain * 0.5)
            }
            _ => pitch_adjustment,
        };

        if turbulence_intensity > self.config.turbulence_intensity_threshold * 1.5 {
            softened = true;
            let mut state_cache = self.state_cache.blocking_lock();
            if let Some(state) = state_cache.get_mut(key) {
                state.active_constraint_softening = true;
                state.constraint_violations = state.constraint_violations.saturating_add(1);
            }
            warn!("极端湍流条件 - 约束软化已激活");
        }

        (adjusted, softened)
    }

    fn apply_constraint_softening(
        &self,
        pitch_angle: f64,
        last_pitch: f64,
        constraint_softening: bool,
    ) -> (f64, f64) {
        let mut effective_min = self.config.min_pitch_angle_deg;
        let mut effective_max = self.config.max_pitch_angle_deg;

        if constraint_softening {
            effective_min -= self.config.maximum_constraint_violation_deg;
            effective_max += self.config.maximum_constraint_violation_deg;
        }

        let mut delta = pitch_angle - last_pitch;
        let max_delta = if constraint_softening {
            self.config.maximum_pitch_delta_deg
        } else {
            self.config.max_pitch_rate_deg_per_sec * 2.0
        };

        delta = delta.max(-max_delta).min(max_delta);
        let final_pitch = (last_pitch + delta).max(effective_min).min(effective_max);

        let violation = if final_pitch < self.config.min_pitch_angle_deg {
            self.config.min_pitch_angle_deg - final_pitch
        } else if final_pitch > self.config.max_pitch_angle_deg {
            final_pitch - self.config.max_pitch_angle_deg
        } else {
            0.0
        };

        (final_pitch, violation)
    }

    fn apply_control_smoothing(
        &self,
        key: &str,
        new_pitch: f64,
        blade_index: usize,
    ) -> f64 {
        let mut state_cache = self.state_cache.blocking_lock();
        if let Some(state) = state_cache.get_mut(key) {
            if state.last_pitch_commands.len() < 3 {
                state.last_pitch_commands.push(new_pitch);
                return new_pitch;
            }

            let last_pitch = state.last_pitch_commands[blade_index.min(state.last_pitch_commands.len() - 1)];
            let smoothed = self.config.control_smoothing_factor * new_pitch
                + (1.0 - self.config.control_smoothing_factor) * last_pitch;

            if blade_index < state.last_pitch_commands.len() {
                state.last_pitch_commands[blade_index] = smoothed;
            }

            smoothed
        } else {
            new_pitch
        }
    }

    fn compute_mpc(
        &self,
        turbine_id: &str,
        blade_id: &str,
        wind_speed: f64,
        rotor_speed: f64,
        avg_strain: f64,
        last_pitches: [f64; 3],
    ) -> (MPCOutput, FilteredSignal, bool) {
        let key = format!("{}:{}", turbine_id, blade_id);

        let filtered = self.filter_input_signals(&key, wind_speed, avg_strain);
        let regime = self.detect_turbulence_regime(filtered.turbulence_intensity);

        let blade_index = match blade_id {
            "A" => 0,
            "B" => 1,
            "C" => 2,
            _ => 0,
        };

        let strain_deviation = (filtered.strain - 35.0) / 35.0;
        let wind_deviation = (filtered.wind_speed - self.config.wind_speed_rated) / self.config.wind_speed_rated;

        let mut pitch_adjustment = if strain_deviation > 0.0 {
            strain_deviation * 8.0 + wind_deviation * 3.0
        } else {
            strain_deviation * 5.0
        };

        let (robust_adjustment, constraint_softening) = self.apply_robust_control_adjustment(
            &key, pitch_adjustment, filtered.turbulence_intensity
        );
        pitch_adjustment = robust_adjustment;

        pitch_adjustment = pitch_adjustment.max(-self.config.max_pitch_rate_deg_per_sec)
            .min(self.config.max_pitch_rate_deg_per_sec);

        let mut optimal_pitches = last_pitches;
        let raw_new_pitch = (optimal_pitches[blade_index] + pitch_adjustment)
            .max(self.config.min_pitch_angle_deg)
            .min(self.config.max_pitch_angle_deg);

        let (final_pitch, constraint_violation) = self.apply_constraint_softening(
            raw_new_pitch, last_pitches[blade_index], constraint_softening
        );

        let smoothed_pitch = self.apply_control_smoothing(&key, final_pitch, blade_index);
        let mut optimal_pitches = optimal_pitches;
        optimal_pitches[blade_index] = smoothed_pitch;

        if constraint_violation > 0.0 {
            warn!("约束软化 - 变桨角度违反约束 {:.2}°", constraint_violation);
        }

        let mut constraint_violations = Vec::new();
        for (i, &pitch) in optimal_pitches.iter().enumerate() {
            let delta = pitch - last_pitches[i];
            if delta.abs() > self.config.max_pitch_rate_deg_per_sec {
                if !constraint_softening {
                    constraint_violations.push(
                        format!("Blade {} pitch rate {:.1}°/s exceeds limit {:.1}°/s",
                            (b'A' + i as u8) as char, delta.abs(), self.config.max_pitch_rate_deg_per_sec)
                    );
                }
            }
        }

        let predicted_reduction = if filtered.wind_speed > self.config.wind_speed_rated {
            0.30 + (filtered.wind_speed - self.config.wind_speed_rated) * 0.02
        } else {
            0.20 + filtered.wind_speed * 0.01
        };

        let turbulence_factor = match regime {
            "high" => 0.85,
            "medium" => 0.95,
            _ => 1.0,
        };
        let adjusted_predicted_reduction = (predicted_reduction * turbulence_factor).min(0.40);

        let youngs_modulus = 45.0e9;
        let section_modulus = 0.02;
        let stress = filtered.strain * 1.0e-6 * youngs_modulus;
        let base_moment = stress * section_modulus * 1.05;

        let predicted_moments = [
            base_moment * (1.0 - adjusted_predicted_reduction * 0.9),
            base_moment * (1.0 - adjusted_predicted_reduction),
            base_moment * (1.0 - adjusted_predicted_reduction * 1.1),
        ];

        let output = MPCOutput {
            optimal_pitch_angles: optimal_pitches,
            predicted_load_reduction: adjusted_predicted_reduction,
            predicted_bending_moments: predicted_moments,
            constraint_violations,
            prediction_horizon: self.config.mpc_prediction_horizon,
            control_horizon: self.config.mpc_control_horizon,
            computational_time_ms: 0.0,
        };

        (output, filtered, constraint_softening)
    }

    async fn handle_message(&self, msg: MPCWorkerMessage) -> bool {
        match msg {
            MPCWorkerMessage::ComputeStrategy {
                turbine_id,
                blade_id,
                wind_speed,
                rotor_speed,
                avg_strain,
                last_pitches,
                respond_to,
            } => {
                let key = format!("{}:{}", turbine_id, blade_id);
                debug!("MPC Worker 收到计算请求: {}", key);

                let (output, filtered, softened) = self.compute_mpc(
                    &turbine_id,
                    &blade_id,
                    wind_speed,
                    rotor_speed,
                    avg_strain,
                    last_pitches,
                );

                let result = MPCComputationResult {
                    key: key.clone(),
                    mpc_output: output.clone(),
                    filtered_signal: filtered.clone(),
                    constraint_softening: softened,
                    computed_at: chrono::Utc::now(),
                };

                let mut history = self.computation_history.lock().await;
                history.push(result);
                if history.len() > 1000 {
                    history.drain(0..history.len() - 1000);
                }

                let _ = respond_to.send((output, filtered, softened));
                false
            }
            MPCWorkerMessage::GetState { key, respond_to } => {
                let state_cache = self.state_cache.lock().await;
                let state = state_cache.get(&key).cloned();
                let _ = respond_to.send(state);
                false
            }
            MPCWorkerMessage::ResetState { key } => {
                let mut state_cache = self.state_cache.lock().await;
                state_cache.remove(&key);
                info!("MPC 状态已重置: {}", key);
                false
            }
            MPCWorkerMessage::Shutdown => {
                info!("MPC Worker 收到关闭信号");
                true
            }
        }
    }

    pub fn get_sender(&self) -> Sender<MPCWorkerMessage> {
        self.mpc_sender.clone()
    }
}

pub async fn start_mpc_worker(
    worker: MPCWorker,
    mut shutdown_rx: tokio::sync::mpsc::Receiver<()>,
) {
    info!("MPC独立计算任务已启动");

    let receiver = worker.receiver.clone();

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("MPC Worker 正在关闭");
                break;
            }
            msg = async {
                let mut rx = receiver.lock().await;
                rx.recv().await
            } => {
                match msg {
                    Some(msg) => {
                        if worker.handle_message(msg).await {
                            break;
                        }
                    }
                    None => {
                        warn!("MPC Worker 通道已关闭");
                        break;
                    }
                }
            }
        }
    }

    info!("MPC独立计算任务已关闭");
}

pub fn create_mpc_channel(buffer_size: usize) -> (Sender<MPCWorkerMessage>, Receiver<MPCWorkerMessage>) {
    tokio::sync::mpsc::channel::<MPCWorkerMessage>(buffer_size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn create_test_worker() -> MPCWorker {
        let config = LoadReductionConfig::default();
        let (tx, rx) = create_mpc_channel(10);
        MPCWorker::new(config, rx, tx)
    }

    #[test]
    fn test_filter_input_signals_initial() {
        let worker = create_test_worker();
        
        let filtered = worker.filter_input_signals("WT001:A", 12.0, 40.0);
        
        assert_relative_eq!(filtered.wind_speed, 12.0, epsilon = 1e-9);
        assert_relative_eq!(filtered.strain, 40.0, epsilon = 1e-9);
        assert!(filtered.turbulence_intensity >= 0.0);
    }

    #[test]
    fn test_filter_input_signals_ema_smoothing() {
        let worker = create_test_worker();
        
        let _ = worker.filter_input_signals("WT001:A", 12.0, 40.0);
        let filtered = worker.filter_input_signals("WT001:A", 15.0, 45.0);
        
        assert!(filtered.wind_speed > 12.0 && filtered.wind_speed < 15.0);
        assert!(filtered.strain > 40.0 && filtered.strain < 45.0);
    }

    #[test]
    fn test_detect_turbulence_regime_low() {
        let worker = create_test_worker();
        
        let regime = worker.detect_turbulence_regime(0.05);
        assert_eq!(regime, "low");
    }

    #[test]
    fn test_detect_turbulence_regime_medium() {
        let worker = create_test_worker();
        
        let regime = worker.detect_turbulence_regime(0.15);
        assert_eq!(regime, "medium");
    }

    #[test]
    fn test_detect_turbulence_regime_high() {
        let worker = create_test_worker();
        
        let regime = worker.detect_turbulence_regime(0.3);
        assert_eq!(regime, "high");
    }

    #[test]
    fn test_apply_robust_control_adjustment_low_turbulence() {
        let worker = create_test_worker();
        
        let (adjustment, softening) = worker.apply_robust_control_adjustment(
            "WT001:A", 5.0, 0.05
        );
        
        assert_relative_eq!(adjustment, 5.0, epsilon = 1e-9);
        assert!(!softening);
    }

    #[test]
    fn test_apply_robust_control_adjustment_high_turbulence() {
        let worker = create_test_worker();
        
        let (adjustment, softening) = worker.apply_robust_control_adjustment(
            "WT001:A", 5.0, 0.25
        );
        
        assert!(adjustment < 5.0);
        assert!(adjustment > 0.0);
        assert!(softening);
    }

    #[test]
    fn test_apply_constraint_softening_no_softening() {
        let worker = create_test_worker();
        
        let (pitch, violation) = worker.apply_constraint_softening(
            5.0, 3.0, false
        );
        
        assert_relative_eq!(pitch, 5.0, epsilon = 1e-9);
        assert_relative_eq!(violation, 0.0, epsilon = 1e-9);
    }

    #[test]
    fn test_apply_constraint_softening_with_violation() {
        let worker = create_test_worker();
        
        let (pitch, violation) = worker.apply_constraint_softening(
            15.0, 5.0, true
        );
        
        assert!(pitch > 5.0);
        assert!(violation > 0.0);
    }

    #[test]
    fn test_compute_mpc_basic() {
        let worker = create_test_worker();
        
        let (output, filtered, softened) = worker.compute_mpc(
            "WT001", "A", 12.0, 12.0, 40.0, [3.0, 3.0, 3.0]
        );
        
        assert_eq!(output.optimal_pitch_angles.len(), 3);
        assert!(output.predicted_load_reduction > 0.0);
        assert!(output.predicted_load_reduction <= 0.40);
        assert!(filtered.turbulence_intensity >= 0.0);
    }

    #[test]
    fn test_compute_mpc_high_wind_speed() {
        let worker = create_test_worker();
        
        let (output, _, _) = worker.compute_mpc(
            "WT001", "A", 25.0, 12.0, 60.0, [5.0, 5.0, 5.0]
        );
        
        assert!(output.predicted_load_reduction >= 0.25);
    }

    #[test]
    fn test_compute_mpc_blade_index_a() {
        let worker = create_test_worker();
        
        let (output, _, _) = worker.compute_mpc(
            "WT001", "A", 12.0, 12.0, 50.0, [3.0, 3.0, 3.0]
        );
        
        assert!(output.optimal_pitch_angles[0] != 3.0 || 
                output.optimal_pitch_angles[1] != 3.0 || 
                output.optimal_pitch_angles[2] != 3.0);
    }

    #[test]
    fn test_compute_mpc_pitch_rate_limit() {
        let worker = create_test_worker();
        
        let (output, _, _) = worker.compute_mpc(
            "WT001", "A", 12.0, 12.0, 100.0, [0.0, 0.0, 0.0]
        );
        
        let max_delta = output.optimal_pitch_angles.iter()
            .map(|&p| (p - 0.0).abs())
            .fold(0.0, f64::max);
        
        assert!(max_delta <= worker.config.max_pitch_rate_deg_per_sec + 2.0);
    }

    #[test]
    fn test_create_mpc_channel() {
        let (tx, rx) = create_mpc_channel(10);
        
        assert_eq!(tx.capacity(), 10);
    }
}
