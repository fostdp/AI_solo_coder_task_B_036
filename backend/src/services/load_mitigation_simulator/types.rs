use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use crate::models::load_reduction::MPCOutput;

#[derive(Clone, Debug)]
pub struct FilteredSignal {
    pub wind_speed: f64,
    pub strain: f64,
    pub turbulence_intensity: f64,
    pub wind_speed_variance: f64,
}

#[derive(Clone)]
pub struct RobustMPCState {
    pub filtered_wind_speed: f64,
    pub filtered_strain: f64,
    pub wind_speed_history: Vec<f64>,
    pub strain_history: Vec<f64>,
    pub last_pitch_commands: Vec<f64>,
    pub constraint_violations: u32,
    pub active_constraint_softening: bool,
}

impl Default for RobustMPCState {
    fn default() -> Self {
        Self {
            filtered_wind_speed: 0.0,
            filtered_strain: 0.0,
            wind_speed_history: Vec::new(),
            strain_history: Vec::new(),
            last_pitch_commands: Vec::new(),
            constraint_violations: 0,
            active_constraint_softening: false,
        }
    }
}

#[derive(Debug)]
pub enum MPCWorkerMessage {
    ComputeStrategy {
        turbine_id: String,
        blade_id: String,
        wind_speed: f64,
        rotor_speed: f64,
        avg_strain: f64,
        last_pitches: [f64; 3],
        respond_to: tokio::sync::oneshot::Sender<(MPCOutput, FilteredSignal, bool)>,
    },
    GetState {
        key: String,
        respond_to: tokio::sync::oneshot::Sender<Option<RobustMPCState>>,
    },
    ResetState {
        key: String,
    },
    Shutdown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MPCComputationResult {
    pub key: String,
    pub mpc_output: MPCOutput,
    pub filtered_signal: FilteredSignal,
    pub constraint_softening: bool,
    pub computed_at: DateTime<Utc>,
}
