use std::sync::Arc;
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::Mutex;
use tracing::{info, debug, error, warn};
use chrono::{DateTime, Duration, Utc};
use crate::models::strain::StrainData;
use super::config::FatigueConfig;
use super::damage_calculator::DamageCalculator;

#[derive(Debug)]
pub enum FatigueTaskMessage {
    ProcessStrainData {
        turbine_id: String,
        blade_id: String,
        section: String,
        data: Vec<StrainData>,
        respond_to: Option<Sender<f64>>,
    },
    ForceUpdate {
        turbine_id: String,
        blade_id: String,
        section: String,
    },
    GetDamage {
        turbine_id: String,
        blade_id: String,
        section: String,
        respond_to: Sender<Option<f64>>,
    },
    Shutdown,
}

pub struct FatiguePredictorTask {
    config: Arc<FatigueConfig>,
    damage_calculator: Arc<DamageCalculator>,
    receiver: Arc<Mutex<Receiver<FatigueTaskMessage>>>,
    last_processed: Arc<Mutex<std::collections::HashMap<String, DateTime<Utc>>>>,
}

impl FatiguePredictorTask {
    pub fn new(
        config: FatigueConfig,
        damage_calculator: Arc<DamageCalculator>,
        receiver: Receiver<FatigueTaskMessage>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            damage_calculator,
            receiver: Arc::new(Mutex::new(receiver)),
            last_processed: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }

    async fn process_strain_data(
        &self,
        turbine_id: &str,
        blade_id: &str,
        section: &str,
        data: Vec<StrainData>,
        respond_to: Option<Sender<f64>>,
    ) {
        if data.is_empty() {
            if let Some(tx) = respond_to {
                let _ = tx.send(0.0).await;
            }
            return;
        }

        let cache_key = format!("{}:{}:{}", turbine_id, blade_id, section);
        let (processed_data, quality_report) = self.damage_calculator.preprocess_strain_data(&data, &cache_key);

        if processed_data.is_empty() {
            warn!("预处理后无有效应变数据: {}", cache_key);
            if let Some(tx) = respond_to {
                let _ = tx.send(0.0).await;
            }
            return;
        }

        let strain_values: Vec<f64> = processed_data.iter()
            .map(|s| s.strain_value)
            .collect();

        let avg_temperature = processed_data.iter()
            .map(|s| s.temperature)
            .sum::<f64>() / processed_data.len() as f64;

        let (strain_amplitudes, cycle_counts) = self.damage_calculator.rainflow_counting(&strain_values);

        let input = super::types::MinerInput {
            strain_amplitudes,
            cycle_counts: cycle_counts.clone(),
            section: section.to_string(),
            temperature: avg_temperature,
        };

        let incremental_damage = self.damage_calculator.calculate_miner_damage(input);

        let has_quality_issue = quality_report.outlier_removed > 0
            || quality_report.gaps_detected > 0
            || quality_report.max_gap_seconds > self.config.max_data_gap_seconds * 2;

        let adjusted_damage = self.damage_calculator.update_damage_record(
            &cache_key,
            incremental_damage,
            cycle_counts.iter().sum(),
            Utc::now(),
            has_quality_issue,
        );

        let mut last_processed = self.last_processed.lock().await;
        last_processed.insert(cache_key.clone(), Utc::now());
        drop(last_processed);

        debug!("疲劳计算完成 - {}: 增量损伤={:.6}, 调整后={:.6}, 循环数={}",
            cache_key, incremental_damage, adjusted_damage,
            cycle_counts.iter().sum::<u64>());

        if let Some(tx) = respond_to {
            let _ = tx.send(adjusted_damage).await;
        }
    }

    async fn handle_message(&self, msg: FatigueTaskMessage) -> bool {
        match msg {
            FatigueTaskMessage::ProcessStrainData { turbine_id, blade_id, section, data, respond_to } => {
                self.process_strain_data(&turbine_id, &blade_id, &section, data, respond_to).await;
                false
            }
            FatigueTaskMessage::ForceUpdate { turbine_id, blade_id, section } => {
                debug!("强制更新疲劳损伤: {}/{}/{}", turbine_id, blade_id, section);
                false
            }
            FatigueTaskMessage::GetDamage { turbine_id, blade_id, section, respond_to } => {
                let key = format!("{}:{}:{}", turbine_id, blade_id, section);
                let record = self.damage_calculator.get_or_create_record(&key);
                let _ = respond_to.send(Some(record.cumulative_damage)).await;
                false
            }
            FatigueTaskMessage::Shutdown => {
                info!("疲劳预测任务收到关闭信号");
                true
            }
        }
    }

    async fn scheduled_update(&self) {
        let interval = Duration::minutes(30);
        loop {
            tokio::time::sleep(tokio::time::Duration::from_secs(interval.num_seconds() as u64)).await;
            debug!("执行定时疲劳损伤检查");
        }
    }
}

pub async fn start_fatigue_predictor_task(
    task: FatiguePredictorTask,
    mut shutdown_rx: tokio::sync::mpsc::Receiver<()>,
) {
    info!("疲劳寿命预测独立任务已启动");

    let receiver = task.receiver.clone();
    let scheduled_task = tokio::spawn(async move {
        task.scheduled_update().await;
    });

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("疲劳预测任务正在关闭");
                scheduled_task.abort();
                break;
            }
            msg = async {
                let mut rx = receiver.lock().await;
                rx.recv().await
            } => {
                match msg {
                    Some(msg) => {
                        if task.handle_message(msg).await {
                            scheduled_task.abort();
                            break;
                        }
                    }
                    None => {
                        warn!("疲劳预测任务通道已关闭");
                        break;
                    }
                }
            }
        }
    }

    info!("疲劳寿命预测独立任务已关闭");
}

pub fn create_fatigue_task_channel(buffer_size: usize) -> (Sender<FatigueTaskMessage>, Receiver<FatigueTaskMessage>) {
    tokio::sync::mpsc::channel::<FatigueTaskMessage>(buffer_size)
}
