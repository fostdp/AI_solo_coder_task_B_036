pub mod config;
pub mod types;
pub mod service;
pub mod inventory_sync;

pub use config::MaintenanceConfig;
pub use types::{InventoryState, InventorySyncMessage};
pub use service::RepairDecisionMaker;
pub use inventory_sync::{InventorySyncService, start_inventory_sync_service, create_inventory_channel};
