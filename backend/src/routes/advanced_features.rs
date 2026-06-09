use axum::{
    extract::{Query, State, Path},
    http::StatusCode,
    response::IntoResponse,
    Json,
    routing::{get, post},
    Router,
};
use serde::{Deserialize, Serialize};
use utoipa::{ToSchema, OpenApi};
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::sync::Arc;

use crate::AppState;
use crate::models::fatigue::{FatigueLifePrediction, FatigueLifeHistory, FatigueThreshold};
use crate::models::lightning::{LightningStrike, LightningDamageAssessment, LightningAttachmentPoint};
use crate::models::load_reduction::{LoadReductionSimulation, LoadComparison, LoadReductionTelemetry};
use crate::models::maintenance::{MaintenanceDecision, MaintenancePlan};
use crate::models::response::ApiResponse;

#[derive(Debug, Deserialize, ToSchema)]
pub struct LightningStrikeQuery {
    pub turbine_id: String,
    pub longitude: f64,
    pub latitude: f64,
    pub distance_to_turbine: f64,
    pub current_amplitude_ka: f64,
    pub polarity: String,
    pub rise_time_us: f64,
    pub stroke_multiplicity: u32,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MaintenanceDecisionQuery {
    pub method: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MaintenancePlanQuery {
    pub time_horizon_days: Option<u32>,
}

#[derive(OpenApi)]
#[openapi(
    paths(
        predict_fatigue_life,
        get_fatigue_history,
        get_high_fatigue_sections,
        assess_lightning_damage,
        get_lightning_history,
        ingest_lightning_strike,
        simulate_load_reduction,
        get_load_comparison,
        get_mpc_state,
        generate_maintenance_priorities,
        generate_maintenance_plan,
        get_inventory_status,
        sync_inventory_state,
        force_inventory_sync,
    ),
    components(
        schemas(
            FatigueLifePrediction,
            FatigueLifeHistory,
            FatigueThreshold,
            LightningStrike,
            LightningDamageAssessment,
            LightningAttachmentPoint,
            LoadReductionSimulation,
            LoadComparison,
            LoadReductionTelemetry,
            MaintenanceDecision,
            MaintenancePlan,
            LightningStrikeQuery,
        )
    ),
    tags(
        (name = "fatigue", description = "叶片疲劳寿命预测接口"),
        (name = "lightning", description = "雷击损伤评估接口"),
        (name = "load_reduction", description = "主动降载控制仿真接口"),
        (name = "maintenance", description = "维修策略决策支持接口"),
    )
)]
pub struct AdvancedFeaturesApiDoc;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/advanced/fatigue/predict/:turbine_id/:blade_id/:section", get(predict_fatigue_life))
        .route("/api/advanced/fatigue/history/:turbine_id/:blade_id/:section", get(get_fatigue_history))
        .route("/api/advanced/fatigue/high-fatigue-sections/:turbine_id/:blade_id", get(get_high_fatigue_sections))
        .route("/api/advanced/lightning/assess/:turbine_id/:blade_id", get(assess_lightning_damage))
        .route("/api/advanced/lightning/history/:turbine_id/:blade_id", get(get_lightning_history))
        .route("/api/advanced/lightning/ingest/:turbine_id/:blade_id", post(ingest_lightning_strike))
        .route("/api/advanced/load-reduction/simulate/:turbine_id/:blade_id", get(simulate_load_reduction))
        .route("/api/advanced/load-reduction/comparison/:turbine_id/:blade_id/:section", get(get_load_comparison))
        .route("/api/advanced/load-reduction/mpc-state/:turbine_id/:blade_id", get(get_mpc_state))
        .route("/api/advanced/maintenance/priorities", get(generate_maintenance_priorities))
        .route("/api/advanced/maintenance/plan", get(generate_maintenance_plan))
        .route("/api/advanced/maintenance/inventory", get(get_inventory_status))
        .route("/api/advanced/maintenance/inventory/sync", post(sync_inventory_state))
        .route("/api/advanced/maintenance/inventory/force-sync", post(force_inventory_sync))
}

pub async fn predict_fatigue_life(
    State(state): State<AppState>,
    Path((turbine_id, blade_id, section)): Path<(String, String, String)>,
) -> impl IntoResponse {
    let result = state.fatigue_predictor.as_ref()
        .predict_blade_life(&turbine_id, &blade_id, &section)
        .await;

    match result {
        Some(prediction) => (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(prediction)),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<FatigueLifePrediction>::error("无法计算疲劳寿命")),
        ),
    }
}

pub async fn get_fatigue_history(
    State(state): State<AppState>,
    Path((turbine_id, blade_id, section)): Path<(String, String, String)>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let hours = params.get("hours")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(168);
    
    let result = state.fatigue_predictor.as_ref()
        .get_fatigue_history(&turbine_id, &blade_id, &section, hours)
        .await;

    match result {
        Some(history) => (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(history)),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<FatigueLifeHistory>::error("无法获取疲劳历史")),
        ),
    }
}

pub async fn get_high_fatigue_sections(
    State(state): State<AppState>,
    Path((turbine_id, blade_id)): Path<(String, String)>,
) -> impl IntoResponse {
    let sections = state.fatigue_predictor.as_ref()
        .get_high_fatigue_sections(&turbine_id, &blade_id);
    (
        StatusCode::OK,
        Json(ApiResponse::success_with_data(sections)),
    )
}

pub async fn assess_lightning_damage(
    State(state): State<AppState>,
    Path((turbine_id, blade_id)): Path<(String, String)>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let strike_id = params.get("strike_id").map(|s| s.as_str());
    
    let result = state.lightning_assessor.as_ref()
        .assess_lightning_damage_by_id(&turbine_id, &blade_id, strike_id)
        .await;

    match result {
        Some(assessment) => (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(assessment)),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<LightningDamageAssessment>::error("无法评估雷击损伤")),
        ),
    }
}

pub async fn get_lightning_history(
    State(state): State<AppState>,
    Path((turbine_id, blade_id)): Path<(String, String)>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let hours = params.get("hours")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(720);
    
    let result = state.lightning_assessor.as_ref()
        .get_lightning_history(&turbine_id, &blade_id, hours)
        .await;

    (
        StatusCode::OK,
        Json(ApiResponse::success_with_data(result)),
    )
}

pub async fn ingest_lightning_strike(
    State(state): State<AppState>,
    Path((turbine_id, blade_id)): Path<(String, String)>,
    Json(query): Json<LightningStrikeQuery>,
) -> impl IntoResponse {
    let strike = LightningStrike {
        strike_id: state.lightning_assessor.as_ref().create_strike_id(),
        turbine_id: query.turbine_id,
        longitude: query.longitude,
        latitude: query.latitude,
        distance_to_turbine: query.distance_to_turbine,
        current_amplitude_ka: query.current_amplitude_ka,
        polarity: query.polarity,
        rise_time_us: query.rise_time_us,
        stroke_multiplicity: query.stroke_multiplicity,
        timestamp: Utc::now(),
    };

    let result = state.lightning_assessor.as_ref()
        .ingest_lightning_strike(strike)
        .await;

    match result {
        Some(assessment) => (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(assessment)),
        ),
        None => (
            StatusCode::ACCEPTED,
            Json(ApiResponse::<LightningDamageAssessment>::success("雷击事件已记录，无需立即评估")),
        ),
    }
}

pub async fn simulate_load_reduction(
    State(state): State<AppState>,
    Path((turbine_id, blade_id)): Path<(String, String)>,
) -> impl IntoResponse {
    let result = state.load_mitigation_simulator.as_ref()
        .simulate_load_reduction(&turbine_id, &blade_id)
        .await;

    match result {
        Some(simulation) => (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(simulation)),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<LoadReductionSimulation>::error("无法完成降载仿真")),
        ),
    }
}

pub async fn get_load_comparison(
    State(state): State<AppState>,
    Path((turbine_id, blade_id, section)): Path<(String, String, String)>,
) -> impl IntoResponse {
    let result = state.load_mitigation_simulator.as_ref()
        .get_load_comparison(&turbine_id, &blade_id, &section)
        .await;

    match result {
        Some(comparison) => (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(comparison)),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<LoadComparison>::error("无足够数据进行载荷对比")),
        ),
    }
}

pub async fn get_mpc_state(
    State(state): State<AppState>,
    Path((turbine_id, blade_id)): Path<(String, String)>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    use crate::services::load_mitigation_simulator::types::MPCWorkerMessage;
    use tokio::sync::oneshot;
    
    let key = params.get("key").map(|s| s.clone()).unwrap_or_else(|| format!("{}:{}", turbine_id, blade_id));
    
    let (tx, rx) = oneshot::channel();
    let msg = MPCWorkerMessage::GetState { key: key.clone(), respond_to: tx };
    
    if let Err(e) = state.pipeline.mpc_worker_sender.send(msg).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<String>::error(&format!("发送MPC状态请求失败: {}", e))),
        );
    }
    
    match rx.await {
        Ok(Some(state_data)) => (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(state_data)),
        ),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<String>::error(&format!("未找到键为 {} 的MPC状态", key))),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<String>::error(&format!("接收MPC状态失败: {}", e))),
        ),
    }
}

pub async fn generate_maintenance_priorities(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let method = params.get("method").map(|s| s.as_str());
    let decision = state.repair_decision_maker.as_ref()
        .generate_maintenance_priorities(method)
        .await;

    (
        StatusCode::OK,
        Json(ApiResponse::success_with_data(decision)),
    )
}

pub async fn generate_maintenance_plan(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let time_horizon = params.get("time_horizon_days")
        .and_then(|s| s.parse::<u32>().ok());

    let result = state.repair_decision_maker.as_ref()
        .generate_maintenance_plan(time_horizon)
        .await;

    match result {
        Some(plan) => (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(plan)),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<MaintenancePlan>::error("无需要维修的叶片")),
        ),
    }
}

pub async fn get_inventory_status(
    State(state): State<AppState>,
) -> impl IntoResponse {
    let status = state.repair_decision_maker.as_ref()
        .get_inventory_status();

    (
        StatusCode::OK,
        Json(ApiResponse::success_with_data(status)),
    )
}

pub async fn sync_inventory_state(
    State(state): State<AppState>,
) -> impl IntoResponse {
    let result = state.repair_decision_maker.as_ref()
        .sync_inventory_state()
        .await;

    match result {
        Ok(()) => (
            StatusCode::OK,
            Json(ApiResponse::<String>::success("库存同步成功")),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<String>::error(&format!("库存同步失败: {}", e))),
        ),
    }
}

pub async fn force_inventory_sync(
    State(state): State<AppState>,
) -> impl IntoResponse {
    let result = state.repair_decision_maker.as_ref()
        .force_inventory_sync()
        .await;

    match result {
        Ok(()) => (
            StatusCode::OK,
            Json(ApiResponse::<String>::success("强制库存同步成功")),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<String>::error(&format!("强制库存同步失败: {}", e))),
        ),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct IngestLightningRequest {
    pub strike: IngestLightningStrike,
    pub ae_mutation_signals: Vec<IngestAEMutationSignal>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct IngestLightningStrike {
    pub strike_id: String,
    pub timestamp: String,
    pub latitude: f64,
    pub longitude: f64,
    pub current_amplitude: f64,
    pub peak_current: f64,
    pub rise_time: f64,
    pub duration: f64,
    pub energy: f64,
    pub distance_to_turbine: f64,
    pub bearing: f64,
    pub detection_system: String,
    pub lightning_type: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct IngestAEMutationSignal {
    pub turbine_id: String,
    pub blade_id: String,
    pub sensor_id: String,
    pub timestamp: String,
    pub amplitude: f64,
    pub duration: f64,
    pub frequency_peak: f64,
    pub energy: f64,
    pub mutation_factor: f64,
    pub is_lightning_induced: bool,
}

pub async fn ingest_lightning_data(
    State(state): State<AppState>,
    Json(request): Json<IngestLightningRequest>,
) -> impl IntoResponse {
    let strike = LightningStrike {
        strike_id: request.strike.strike_id.clone(),
        turbine_id: request.ae_mutation_signals.first()
            .map(|s| s.turbine_id.clone())
            .unwrap_or_else(|| "UNKNOWN".to_string()),
        longitude: request.strike.longitude,
        latitude: request.strike.latitude,
        distance_to_turbine: request.strike.distance_to_turbine,
        current_amplitude_ka: request.strike.current_amplitude,
        polarity: if request.strike.current_amplitude >= 0.0 { "positive".to_string() } else { "negative".to_string() },
        rise_time_us: request.strike.rise_time,
        stroke_multiplicity: 1,
        timestamp: DateTime::parse_from_rfc3339(&request.strike.timestamp)
            .map(|t| t.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now()),
    };

    let assessment = state.lightning_assessor.as_ref()
        .ingest_lightning_strike(strike)
        .await;

    if let Some(assess) = assessment {
        (
            StatusCode::OK,
            Json(ApiResponse::success_with_data(assess)),
        )
    } else {
        (
            StatusCode::OK,
            Json(ApiResponse::<String>::success("雷击数据已保存")),
        )
    }
}

pub async fn ingest_load_reduction_telemetry(
    State(state): State<AppState>,
    Json(telemetry): Json<LoadReductionTelemetry>,
) -> impl IntoResponse {
    let result = state.influxdb.as_ref()
        .write_load_reduction_telemetry(&telemetry)
        .await;

    match result {
        Ok(_) => (
            StatusCode::OK,
            Json(ApiResponse::<String>::success("主动降载遥测数据已保存")),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<String>::error(&format!("数据写入失败: {}", e))),
        ),
    }
}
