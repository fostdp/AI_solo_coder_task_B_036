use std::sync::Arc;
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::Mutex;
use tracing::{info, debug, error, warn};
use crate::models::lightning::{LightningStrike, LightningDamageAssessment};
use crate::models::ae::AEEvent;
use super::config::LightningConfig;
use super::service::LightningAssessor;
use super::types::{LightningAssessmentRecord, LightningEventMessage, StrikeCluster};

pub struct LightningEventProcessor {
    config: Arc<LightningConfig>,
    assessor: Arc<LightningAssessor>,
    receiver: Arc<Mutex<Receiver<LightningEventMessage>>>,
    processing_queue: Arc<Mutex<std::collections::VecDeque<StrikeCluster>>>,
}

impl LightningEventProcessor {
    pub fn new(
        config: LightningConfig,
        assessor: Arc<LightningAssessor>,
        receiver: Receiver<LightningEventMessage>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            assessor,
            receiver: Arc::new(Mutex::new(receiver)),
            processing_queue: Arc::new(Mutex::new(std::collections::VecDeque::new())),
        }
    }

    async fn process_strike(
        &self,
        strike: LightningStrike,
        ae_events: Vec<AEEvent>,
        respond_to: Option<tokio::sync::oneshot::Sender<Option<LightningDamageAssessment>>>,
    ) {
        info!("雷击事件处理器收到雷击: {}, 电流: {:.1}kA",
            strike.strike_id, strike.current_amplitude_ka);

        let assessment = self.assessor.assess_lightning_damage(strike.clone()).await;

        if let Some(assess) = &assessment {
            debug!("雷击评估完成 - {}: 严重度={}, 概率={:.1}%",
                strike.strike_id, assess.severity, assess.damage_probability * 100.0);
        }

        if let Some(tx) = respond_to {
            let _ = tx.send(assessment);
        }
    }

    async fn process_cluster(&self, cluster: StrikeCluster, ae_events: Vec<AEEvent>) {
        info!("处理雷击聚类: {}, 包含 {} 个雷击事件",
            cluster.cluster_id, cluster.strikes.len());

        let assessments = self.assessor.assess_multiple_strikes(cluster.strikes.clone()).await;

        debug!("聚类 {} 处理完成，生成 {} 个评估结果",
            cluster.cluster_id, assessments.len());
    }

    async fn handle_message(&self, msg: LightningEventMessage) -> bool {
        match msg {
            LightningEventMessage::IngestStrike { strike, ae_events, respond_to } => {
                self.process_strike(strike, ae_events, respond_to).await;
                false
            }
            LightningEventMessage::ProcessCluster { cluster, ae_events } => {
                self.process_cluster(cluster, ae_events).await;
                false
            }
            LightningEventMessage::GetAssessment { strike_id, respond_to } => {
                let key = format!("{}:{}", "ALL", strike_id);
                let assessment = self.assessor.assessment_history.lock()
                    .get(&key)
                    .map(|r| r.clone());
                let _ = respond_to.send(assessment);
                false
            }
            LightningEventMessage::Shutdown => {
                info!("雷击事件处理器收到关闭信号");
                true
            }
        }
    }

    async fn queue_monitor(&self) {
        let interval = std::time::Duration::from_secs(30);
        loop {
            tokio::time::sleep(interval).await;
            let queue_len = self.processing_queue.lock().await.len();
            if queue_len > 0 {
                debug!("雷击处理队列长度: {}", queue_len);
            }
        }
    }
}

pub async fn start_lightning_event_processor(
    processor: LightningEventProcessor,
    mut shutdown_rx: tokio::sync::mpsc::Receiver<()>,
) {
    info!("雷击事件独立处理器已启动");

    let receiver = processor.receiver.clone();
    let monitor_task = tokio::spawn(async move {
        processor.queue_monitor().await;
    });

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("雷击事件处理器正在关闭");
                monitor_task.abort();
                break;
            }
            msg = async {
                let mut rx = receiver.lock().await;
                rx.recv().await
            } => {
                match msg {
                    Some(msg) => {
                        if processor.handle_message(msg).await {
                            monitor_task.abort();
                            break;
                        }
                    }
                    None => {
                        warn!("雷击事件处理器通道已关闭");
                        break;
                    }
                }
            }
        }
    }

    info!("雷击事件独立处理器已关闭");
}

pub fn create_lightning_event_channel(buffer_size: usize) -> (Sender<LightningEventMessage>, Receiver<LightningEventMessage>) {
    tokio::sync::mpsc::channel::<LightningEventMessage>(buffer_size)
}
