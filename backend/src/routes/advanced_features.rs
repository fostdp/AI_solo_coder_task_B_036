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
        get_fatigue_life,
        get_fatigue_history,
        get_fatigue_thresholds,
        get_high_fatigue_sections,
        ingest_lightning_strike,
        ingest_lightning_data,
        ingest_load_reduction_telemetry,
        get_lightning_assessments,
        get_lightning_attachment_points,
        simulate_load_reduction,
        get_load_comparison,
        get_maintenance_priorities,
        get_maintenance_plan,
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
            IngestLightningRequest,
            IngestLightningStrike,
            IngestAEMutationSignal,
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
        .route("/api/v2/fatigue/:turbine_id/:blade_id/:section", get(get_fatigue_life))
        .route("/api/v2/fatigue/history/:turbine_id/:blade_id/:section", get(get_fatigue_history))
        .route("/api/v2/fatigue/thresholds", get(get_fatigue_thresholds))
        .route("/api/v2/fatigue/high/:turbine_id/:blade_id", get(get_high_fatigue_sections))
        .route("/api/v2/lightning/strike", post(ingest_lightning_strike))
        .route("/api/v2/lightning/ingest", post(ingest_lightning_data))
        .route("/api/v2/lightning/assessments", get(get_lightning_assessments))
        .route("/api/v2/lightning/attachment/:turbine_id/:strike_id", get(get_lightning_attachment_points))
        .route("/api/v2/load-reduction/simulate/:turbine_id/:blade_id", get(simulate_load_reduction))
        .route("/api/v2/load-reduction/comparison/:turbine_id/:blade_id/:section", get(get_load_comparison))
        .route("/api/v2/load-reduction/telemetry", post(ingest_load_reduction_telemetry))
        .route("/api/v2/maintenance/priorities", get(get_maintenance_priorities))
        .route("/api/v2/maintenance/plan", get(get_maintenance_plan))
}

#[utoipa::path(
    get,
    path = "/api/v2/fatigue/{turbine_id}/{blade_id}/{section}",
    params(
        ("turbine_id" = String, Path, description = "风机编号"),
        ("blade_id" = String, Path, description = "叶片编号"),
        ("section" = String, Path, description = "截面位置 root/mid/tip"),
    ),
    responses(
        (status = 200, description = "疲劳寿命预测成功", body = FatigueLifePrediction),
        (status = 404, description = "未找到数据"),
    ),
    tag = "fatigue"
)]
pub async fn get_fatigue_life(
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

#[utoipa::path(
    get,
    path = "/api/v2/fatigue/history/{turbine_id}/{blade_id}/{section}",
    params(
        ("turbine_id" = String, Path, description = "风机编号"),
        ("blade_id" = String, Path, description = "叶片编号"),
        ("section" = String, Path, description = "截面位置 root/mid/tip"),
    ),
    responses(
        (status = 200, description = "疲劳历史查询成功", body = FatigueLifeHistory),
        (status = 404, description = "未找到数据"),
    ),
    tag = "fatigue"
)]
pub async fn get_fatigue_history(
    State(state): State<AppState>,
    Path((turbine_id, blade_id, section)): Path<(String, String, String)>,
) -> impl IntoResponse {
    let result = state.fatigue_predictor.as_ref()
        .get_fatigue_history(&turbine_id, &blade_id, &section)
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

#[utoipa::path(
    get,
    path = "/api/v2/fatigue/thresholds",
    responses(
        (status = 200, description = "疲劳阈值获取成功", body = FatigueThreshold),
    ),
    tag = "fatigue"
)]
pub async fn get_fatigue_thresholds(
    State(state): State<AppState>,
) -> impl IntoResponse {
    let thresholds = state.fatigue_predictor.as_ref().get_thresholds();
    (
        StatusCode::OK,
        Json(ApiResponse::success_with_data(thresholds)),
    )
}

#[utoipa::path(
    get,
    path = "/api/v2/fatigue/high/{turbine_id}/{blade_id}",
    params(
        ("turbine_id" = String, Path, description = "风机编号"),
        ("blade_id" = String, Path, description = "叶片编号"),
    ),
    responses(
        (status = 200, description = "高疲劳截面获取成功", body = [FatigueLifePrediction]),
    ),
    tag = "fatigue"
)]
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

#[utoipa::path(
    post,
    path = "/api/v2/lightning/strike",
    request_body = LightningStrikeQuery,
    responses(
        (status = 200, description = "雷击评估完成", body = LightningDamageAssessment),
        (status = 202, description = "雷击已接收，无需评估"),
    ),
    tag = "lightning"
)]
pub async fn ingest_lightning_strike(
    State(state): State<AppState>,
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

#[utoipa::path(
    get,
    path = "/api/v2/lightning/assessments",
    params(
        ("turbine_id" = Option<String>, Query, description = "风机编号（可选）"),
        ("limit" = Option<usize>, Query, description = "返回数量限制，默认20"),
    ),
    responses(
        (status = 200, description = "雷击评估历史获取成功", body = [LightningDamageAssessment]),
    ),
    tag = "lightning"
)]
pub async fn get_lightning_assessments(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let turbine_id = params.get("turbine_id").map(|s| s.as_str());
    let limit = params.get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(20);

    let assessments = state.lightning_assessor.as_ref()
        .get_recent_assessments(turbine_id, limit);
    (
        StatusCode::OK,
        Json(ApiResponse::success_with_data(assessments)),
    )
}

#[utoipa::path(
    get,
    path = "/api/v2/lightning/attachment/{turbine_id}/{strike_id}",
    params(
        ("turbine_id" = String, Path, description = "风机编号"),
        ("strike_id" = String, Path, description = "雷击事件ID"),
    ),
    responses(
        (status = 200, description = "雷击附着点获取成功", body = [LightningAttachmentPoint]),
    ),
    tag = "lightning"
)]
pub async fn get_lightning_attachment_points(
    State(state): State<AppState>,
    Path((turbine_id, strike_id)): Path<(String, String)>,
) -> impl IntoResponse {
    let points = state.lightning_assessor.as_ref()
        .get_attachment_points(&turbine_id, &strike_id);
    (
        StatusCode::OK,
        Json(ApiResponse::success_with_data(points)),
    )
}

#[utoipa::path(
    get,
    path = "/api/v2/load-reduction/simulate/{turbine_id}/{blade_id}",
    params(
        ("turbine_id" = String, Path, description = "风机编号"),
        ("blade_id" = String, Path, description = "叶片编号"),
    ),
    responses(
        (status = 200, description = "降载仿真完成", body = LoadReductionSimulation),
        (status = 404, description = "仿真失败"),
    ),
    tag = "load_reduction"
)]
pub async fn simulate_load_reduction(
    State(state): State<AppState>,
    Path((turbine_id, blade_id)): Path<(String, String)>,
) -> impl IntoResponse {
    let result = state.load_reduction_controller.as_ref()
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

#[utoipa::path(
    get,
    path = "/api/v2/load-reduction/comparison/{turbine_id}/{blade_id}/{section}",
    params(
        ("turbine_id" = String, Path, description = "风机编号"),
        ("blade_id" = String, Path, description = "叶片编号"),
        ("section" = String, Path, description = "截面位置 root/mid/tip"),
    ),
    responses(
        (status = 200, description = "载荷对比获取成功", body = LoadComparison),
        (status = 404, description = "无足够数据"),
    ),
    tag = "load_reduction"
)]
pub async fn get_load_comparison(
    State(state): State<AppState>,
    Path((turbine_id, blade_id, section)): Path<(String, String, String)>,
) -> impl IntoResponse {
    let result = state.load_reduction_controller.as_ref()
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

#[utoipa::path(
    get,
    path = "/api/v2/maintenance/priorities",
    params(
        ("method" = Option<String>, Query, description = "决策方法 TOPSIS/AHP，默认TOPSIS"),
    ),
    responses(
        (status = 200, description = "维修优先级生成成功", body = MaintenanceDecision),
    ),
    tag = "maintenance"
)]
pub async fn get_maintenance_priorities(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let method = params.get("method").map(|s| s.as_str());
    let decision = state.maintenance_decision.as_ref()
        .generate_maintenance_priorities(method)
        .await;

    (
        StatusCode::OK,
        Json(ApiResponse::success_with_data(decision)),
    )
}

#[utoipa::path(
    get,
    path = "/api/v2/maintenance/plan",
    params(
        ("time_horizon_days" = Option<u32>, Query, description = "计划时间范围（天），默认30"),
    ),
    responses(
        (status = 200, description = "维修计划生成成功", body = MaintenancePlan),
        (status = 404, description = "无需要维修的叶片"),
    ),
    tag = "maintenance"
)]
pub async fn get_maintenance_plan(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let time_horizon = params.get("time_horizon_days")
        .and_then(|s| s.parse::<u32>().ok());

    let result = state.maintenance_decision.as_ref()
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

#[utoipa::path(
    post,
    path = "/api/v2/lightning/ingest",
    request_body = IngestLightningRequest,
    responses(
        (status = 200, description = "雷击数据接收成功"),
        (status = 500, description = "数据写入失败"),
    ),
    tag = "lightning"
)]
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

    let influx_strike = crate::models::lightning::LightningStrikeRecord {
        strike_id: request.strike.strike_id.clone(),
        timestamp: DateTime::parse_from_rfc3339(&request.strike.timestamp)
            .map(|t| t.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now()),
        latitude: request.strike.latitude,
        longitude: request.strike.longitude,
        current_amplitude: request.strike.current_amplitude,
        peak_current: request.strike.peak_current,
        rise_time: request.strike.rise_time,
        duration: request.strike.duration,
        energy: request.strike.energy,
        distance_to_turbine: request.strike.distance_to_turbine,
        bearing: request.strike.bearing,
        detection_system: request.strike.detection_system,
        lightning_type: request.strike.lightning_type,
    };

    let ae_signals: Vec<crate::models::lightning::AEMutationRecord> = request.ae_mutation_signals
        .iter()
        .map(|s| crate::models::lightning::AEMutationRecord {
            turbine_id: s.turbine_id.clone(),
            blade_id: s.blade_id.clone(),
            sensor_id: s.sensor_id.clone(),
            timestamp: DateTime::parse_from_rfc3339(&s.timestamp)
                .map(|t| t.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now()),
            amplitude: s.amplitude,
            duration: s.duration,
            frequency_peak: s.frequency_peak,
            energy: s.energy,
            mutation_factor: s.mutation_factor,
            is_lightning_induced: s.is_lightning_induced,
        })
        .collect();

    let assessment = state.lightning_assessor.as_ref()
        .ingest_lightning_strike(strike)
        .await;

    let write_result = state.influxdb.as_ref()
        .write_lightning_strike(&influx_strike)
        .await
        .and_then(|_| state.influxdb.as_ref().write_ae_mutation_signals(&ae_signals).await);

    match write_result {
        Ok(_) => {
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
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<String>::error(&format!("数据写入失败: {}", e))),
        ),
    }
}

#[utoipa::path(
    post,
    path = "/api/v2/load-reduction/telemetry",
    request_body = LoadReductionTelemetry,
    responses(
        (status = 200, description = "主动降载遥测数据接收成功"),
        (status = 500, description = "数据写入失败"),
    ),
    tag = "load_reduction"
)]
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
