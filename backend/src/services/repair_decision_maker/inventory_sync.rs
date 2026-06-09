use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::Mutex;
use tracing::{info, debug, warn};
use chrono::{DateTime, Duration, Utc};
use super::config::MaintenanceConfig;
use super::types::{InventoryState, InventorySyncMessage, InventoryProjection};

pub struct InventorySyncService {
    config: Arc<MaintenanceConfig>,
    receiver: Arc<Mutex<Receiver<InventorySyncMessage>>>,
    inventory_state: Arc<Mutex<HashMap<String, InventoryState>>>,
    last_sync_time: Arc<Mutex<DateTime<Utc>>>,
    sync_sender: Sender<InventorySyncMessage>,
}

impl InventorySyncService {
    pub fn new(
        config: MaintenanceConfig,
        receiver: Receiver<InventorySyncMessage>,
        sender: Sender<InventorySyncMessage>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            receiver: Arc::new(Mutex::new(receiver)),
            inventory_state: Arc::new(Mutex::new(HashMap::new())),
            last_sync_time: Arc::new(Mutex::new(Utc::now())),
            sync_sender: sender,
        }
    }

    async fn perform_sync(&self) -> Result<(), String> {
        info!("开始库存同步");
        
        let now = Utc::now();
        
        let mut inventory = self.inventory_state.lock().await;
        
        let sample_parts = vec![
            ("BLD-SEN-001", 25, 5, 10, 172800),
            ("BLD-REP-002", 15, 3, 0, 0),
            ("BLD-ADH-003", 50, 8, 20, 86400),
            ("BLD-TAP-004", 8, 2, 0, 0),
            ("BLD-LEA-005", 12, 4, 5, 259200),
        ];
        
        for (part_num, avail, reserved, in_transit, delivery_secs) in sample_parts {
            let existing = inventory.get(part_num).cloned();
            
            let expected_delivery = if delivery_secs > 0 {
                Some(now + Duration::seconds(delivery_secs))
            } else {
                existing.and_then(|s| s.expected_delivery_date)
            };
            
            let time_since_update = if let Some(existing) = &existing {
                (now - existing.last_updated).num_seconds()
            } else {
                i64::MAX
            };
            
            let is_stale = time_since_update > self.config.inventory_staleness_threshold_minutes * 60;
            
            inventory.insert(part_num.to_string(), InventoryState {
                part_number: part_num.to_string(),
                quantity_available: avail,
                quantity_reserved: reserved,
                quantity_in_transit: in_transit,
                expected_delivery_date: expected_delivery,
                last_updated: now,
                is_stale,
            });
        }
        
        drop(inventory);
        
        *self.last_sync_time.lock().await = now;
        
        debug!("库存同步完成，共 {} 个备件", sample_parts.len());
        Ok(())
    }

    fn check_staleness(&self, inventory: &HashMap<String, InventoryState>) -> Vec<String> {
        let now = Utc::now();
        let threshold = Duration::minutes(self.config.inventory_staleness_threshold_minutes);
        
        inventory.iter()
            .filter(|(_, state)| {
                let age = now - state.last_updated;
                age > threshold
            })
            .map(|(part_num, _)| part_num.clone())
            .collect()
    }

    pub fn calculate_availability_score(&self, parts: &[crate::models::maintenance::SparePart]) -> f64 {
        if parts.is_empty() {
            return 1.0;
        }

        let inventory = self.inventory_state.try_lock();
        let inventory = match inventory {
            Ok(inv) => inv,
            Err(_) => return 0.5,
        };

        let mut total_score = 0.0;
        for part in parts {
            let state = inventory.get(&part.part_number);
            let availability = match state {
                Some(s) => {
                    let available = s.quantity_available as f64;
                    let required = part.quantity_required as f64;
                    let safety_stock = required * self.config.safety_stock_level;
                    
                    if available >= required + safety_stock {
                        1.0
                    } else if available >= required {
                        0.7
                    } else if available > 0.0 {
                        0.4 * (available / required)
                    } else if s.quantity_in_transit > 0 {
                        0.3
                    } else {
                        0.0
                    }
                }
                None => 0.2,
            };
            total_score += availability;
        }

        total_score / parts.len() as f64
    }

    pub fn get_inventory_projection(&self, part_number: &str, days: i64) -> InventoryProjection {
        let now = Utc::now();
        let projected_date = now + Duration::days(days);
        
        let inventory = self.inventory_state.try_lock();
        let state = inventory.and_then(|inv| inv.get(part_number).cloned());
        
        match state {
            Some(state) => {
                let daily_usage = 0.5;
                let projected = state.quantity_available as f64 
                    - daily_usage * days as f64
                    + if let Some(delivery) = state.expected_delivery_date {
                        if delivery <= projected_date {
                            state.quantity_in_transit as f64
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    };
                
                let will_stockout = projected <= 0.0;
                let stockout_days = if will_stockout {
                    Some((state.quantity_available as f64 / daily_usage) as i64)
                } else {
                    None
                };
                
                InventoryProjection {
                    part_number: part_number.to_string(),
                    projected_quantity: projected.max(0.0),
                    days,
                    projected_date,
                    will_stockout,
                    stockout_days,
                }
            }
            None => InventoryProjection {
                part_number: part_number.to_string(),
                projected_quantity: 0.0,
                days,
                projected_date,
                will_stockout: true,
                stockout_days: Some(0),
            },
        }
    }

    async fn handle_message(&self, msg: InventorySyncMessage) -> bool {
        match msg {
            InventorySyncMessage::SyncNow { respond_to } => {
                let result = self.perform_sync().await;
                if let Some(tx) = respond_to {
                    let _ = tx.send(result);
                }
                false
            }
            InventorySyncMessage::UpdateInventory {
                part_number,
                quantity_available,
                quantity_reserved,
                quantity_in_transit,
                expected_delivery_date,
            } => {
                let mut inventory = self.inventory_state.lock().await;
                let now = Utc::now();
                inventory.insert(part_number.clone(), InventoryState {
                    part_number,
                    quantity_available,
                    quantity_reserved,
                    quantity_in_transit,
                    expected_delivery_date,
                    last_updated: now,
                    is_stale: false,
                });
                false
            }
            InventorySyncMessage::GetState { part_number, respond_to } => {
                let inventory = self.inventory_state.lock().await;
                let state = inventory.get(&part_number).cloned();
                let _ = respond_to.send(state);
                false
            }
            InventorySyncMessage::GetAllStates { respond_to } => {
                let inventory = self.inventory_state.lock().await;
                let _ = respond_to.send(inventory.clone());
                false
            }
            InventorySyncMessage::GetStaleParts { respond_to } => {
                let inventory = self.inventory_state.lock().await;
                let stale = self.check_staleness(&inventory);
                let _ = respond_to.send(stale);
                false
            }
            InventorySyncMessage::Shutdown => {
                info!("库存同步服务收到关闭信号");
                true
            }
        }
    }

    async fn scheduled_sync(&self) {
        let interval = Duration::minutes(self.config.inventory_sync_interval_minutes);
        loop {
            tokio::time::sleep(tokio::time::Duration::from_secs(interval.num_seconds() as u64)).await;
            if let Err(e) = self.perform_sync().await {
                warn!("定时库存同步失败: {}", e);
            }
        }
    }

    pub fn get_sender(&self) -> Sender<InventorySyncMessage> {
        self.sync_sender.clone()
    }

    pub fn get_inventory_state(&self) -> Arc<Mutex<HashMap<String, InventoryState>>> {
        self.inventory_state.clone()
    }
}

pub async fn start_inventory_sync_service(
    service: Arc<InventorySyncService>,
    mut shutdown_rx: tokio::sync::mpsc::Receiver<()>,
) {
    info!("库存同步独立服务已启动");

    if let Err(e) = service.perform_sync().await {
        warn!("初始库存同步失败: {}", e);
    }

    let receiver = service.receiver.clone();
    let service_clone = service.clone();
    let scheduled_task = tokio::spawn(async move {
        service_clone.scheduled_sync().await;
    });

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("库存同步服务正在关闭");
                scheduled_task.abort();
                break;
            }
            msg = async {
                let mut rx = receiver.lock().await;
                rx.recv().await
            } => {
                match msg {
                    Some(msg) => {
                        if service.handle_message(msg).await {
                            scheduled_task.abort();
                            break;
                        }
                    }
                    None => {
                        warn!("库存同步服务通道已关闭");
                        break;
                    }
                }
            }
        }
    }

    info!("库存同步独立服务已关闭");
}

pub fn create_inventory_channel(buffer_size: usize) -> (Sender<InventorySyncMessage>, Receiver<InventorySyncMessage>) {
    tokio::sync::mpsc::channel::<InventorySyncMessage>(buffer_size)
}
