//! `PUT /auth/device`: a signed-in device asks to hear of one workspace's
//! Inbox. Only a session counts, never the server token or a personal token:
//! the device is forgotten when the session that registered it ends.

use super::{bearer, unix_now, AuthError};
use crate::api::ApiState;
use crate::db::sha256_hex;
use crate::services::push_devices::NewDevice;
use crate::services::{MemberService, PushDeviceService, SessionService};
use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use std::sync::Arc;
use uuid::Uuid;

const MAX_PLATFORM: usize = 32;
const MAX_TOKEN: usize = 4096;
const ENVIRONMENTS: [&str; 2] = ["production", "sandbox"];

/// The body, held to what the relay accepts for a device.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DeviceBody {
    workspace: Uuid,
    platform: String,
    token: String,
    environment: Option<String>,
    sound: Option<bool>,
}

/// Holds a body axum has read to the relay's limits; any rejection of the
/// body itself is the same `400`.
fn parse(body: Result<Json<DeviceBody>, JsonRejection>) -> Result<DeviceBody, AuthError> {
    let Json(device) = body.map_err(|_| AuthError::Invalid("the body is not a device".into()))?;
    let platform_ok = (1..=MAX_PLATFORM).contains(&device.platform.len())
        && device
            .platform
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if !platform_ok {
        return Err(AuthError::Invalid(
            "a platform is 1 to 32 of a-z, 0-9, _ and -".into(),
        ));
    }
    if !(1..=MAX_TOKEN).contains(&device.token.chars().count()) {
        return Err(AuthError::Invalid("a token is 1 to 4096 characters".into()));
    }
    if let Some(environment) = &device.environment {
        if !ENVIRONMENTS.contains(&environment.as_str()) {
            return Err(AuthError::Invalid(
                "an environment is production or sandbox".into(),
            ));
        }
    }
    Ok(device)
}

/// Stores the device for the session's person, a member of the workspace,
/// then looks at the workspace so its baseline is taken now.
pub(super) async fn register_route(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Result<Json<DeviceBody>, JsonRejection>,
) -> Result<StatusCode, AuthError> {
    let db = &state.engine.db;
    let session_hash = sha256_hex(bearer(&headers).as_bytes());
    let user = SessionService::new(db)
        .user_of(&session_hash, unix_now())
        .await?;
    let user =
        user.ok_or_else(|| AuthError::Forbidden("only a signed-in device registers".into()))?;
    let device = parse(body)?;
    if !MemberService::new(db)
        .is_member(device.workspace, user)
        .await?
    {
        return Err(AuthError::Forbidden(
            "you are not a member of that workspace".into(),
        ));
    }
    let new = NewDevice {
        session_hash: &session_hash,
        user_id: user,
        workspace_id: device.workspace,
        platform: &device.platform,
        token: &device.token,
        environment: device.environment.as_deref(),
        sound: device.sound.unwrap_or(true),
    };
    PushDeviceService::new(db).register(new).await?;
    state.engine.push_observe(device.workspace).await;
    Ok(StatusCode::NO_CONTENT)
}
