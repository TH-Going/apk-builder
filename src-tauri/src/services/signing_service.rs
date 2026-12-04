use crate::core::keytool;
use crate::error::AppResult;
use crate::models::signing::{GenerateKeystoreRequest, KeystoreInspectResult, SigningSecret};
use crate::services::project_service;
use crate::state::AppState;

pub async fn generate_keystore(
    state: &AppState,
    req: GenerateKeystoreRequest,
) -> AppResult<KeystoreInspectResult> {
    let settings = state.get_settings();
    let info = keytool::generate_keystore(&settings, &req).await?;

    // 顺便回写项目里的非敏感证书指纹
    if let Ok(mut proj) = project_service::get_project(state, &req.project_id) {
        proj.signing.keystore_path = info.keystore_path.clone();
        proj.signing.key_alias = info.key_alias.clone();
        proj.signing.sha1 = info.sha1.clone();
        proj.signing.md5 = info.md5.clone();
        proj.signing.sha256 = info.sha256.clone();
        proj.signing.valid_until = info.valid_until.clone();
        proj.signing.has_saved_secret = true;
        let _ = project_service::save_project(state, proj);
    }

    Ok(info)
}

pub async fn inspect_keystore(
    state: &AppState,
    keystore_path: &str,
    preferred_alias: &str,
    explicit_store_pass: Option<&str>,
    project_id: Option<&str>,
) -> AppResult<KeystoreInspectResult> {
    let settings = state.get_settings();
    let info = keytool::inspect_keystore(
        &settings,
        keystore_path,
        preferred_alias,
        explicit_store_pass,
        project_id,
    )
    .await?;

    if let Some(pid) = project_id {
        if let Ok(mut proj) = project_service::get_project(state, pid) {
            proj.signing.keystore_path = info.keystore_path.clone();
            proj.signing.key_alias = info.key_alias.clone();
            proj.signing.sha1 = info.sha1.clone();
            proj.signing.md5 = info.md5.clone();
            proj.signing.sha256 = info.sha256.clone();
            proj.signing.valid_until = info.valid_until.clone();
            let _ = project_service::save_project(state, proj);
        }
    }

    Ok(info)
}

pub fn save_secret(
    state: &AppState,
    project_id: &str,
    store_password: String,
    key_password: String,
) -> AppResult<()> {
    let kp = if key_password.is_empty() {
        store_password.clone()
    } else {
        key_password
    };
    keytool::save_signing_secret(
        project_id,
        &SigningSecret {
            store_password,
            key_password: kp,
        },
    )?;
    state.emit_state_synced("projects", Some(project_id.to_string()));
    Ok(())
}

pub fn has_secret(project_id: &str) -> bool {
    keytool::has_signing_secret(project_id)
}
