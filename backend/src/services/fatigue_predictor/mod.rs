pub mod config;
pub mod types;
pub mod service;
pub mod damage_calculator;
pub mod task;

pub use config::FatigueConfig;
pub use types::{CumulativeDamageRecord, DataQualityReport, MinerInput, MaterialSNCurve};
pub use service::FatiguePredictor;
pub use damage_calculator::DamageCalculator;
pub use task::{FatiguePredictorTask, FatigueTaskMessage, start_fatigue_predictor_task, create_fatigue_task_channel};
