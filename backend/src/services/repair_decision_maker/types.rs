use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use crate::models::maintenance::{MaintenanceDecision, MaintenancePlan};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InventoryState {
    pub part_number: String,
    pub quantity_available: u32,
    pub quantity_reserved: u32,
    pub quantity_in_transit: u32,
    pub expected_delivery_date: Option<DateTime<Utc>>,
    pub last_updated: DateTime<Utc>,
    pub is_stale: bool,
}

impl Default for InventoryState {
    fn default() -> Self {
        Self {
            part_number: String::new(),
            quantity_available: 0,
            quantity_reserved: 0,
            quantity_in_transit: 0,
            expected_delivery_date: None,
            last_updated: Utc::now(),
            is_stale: false,
        }
    }
}

#[derive(Debug)]
pub enum InventorySyncMessage {
    SyncNow {
        respond_to: Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
    },
    UpdateInventory {
        part_number: String,
        quantity_available: u32,
        quantity_reserved: u32,
        quantity_in_transit: u32,
        expected_delivery_date: Option<DateTime<Utc>>,
    },
    GetState {
        part_number: String,
        respond_to: tokio::sync::oneshot::Sender<Option<InventoryState>>,
    },
    GetAllStates {
        respond_to: tokio::sync::oneshot::Sender<std::collections::HashMap<String, InventoryState>>,
    },
    GetStaleParts {
        respond_to: tokio::sync::oneshot::Sender<Vec<String>>,
    },
    Shutdown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InventoryProjection {
    pub part_number: String,
    pub projected_quantity: f64,
    pub days: i64,
    pub projected_date: DateTime<Utc>,
    pub will_stockout: bool,
    pub stockout_days: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MaintenanceResult {
    pub decision: MaintenanceDecision,
    pub plan: Option<MaintenancePlan>,
    pub inventory_status: std::collections::HashMap<String, InventoryState>,
    pub generated_at: DateTime<Utc>,
}
