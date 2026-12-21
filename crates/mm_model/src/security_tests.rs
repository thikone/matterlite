// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn sessions_and_tokens_read_as_the_server_sends_them() {
    let sessions: Vec<UserSession> = serde_json::from_value(serde_json::json!([
        {"id": "s1", "token": "", "create_at": 1, "expires_at": 9, "last_activity_at": 5,
         "user_id": "u", "device_id": "", "roles": "system_user", "is_oauth": false,
         "props": {"platform": "Windows", "os": "Windows 10", "browser": "Chrome/120.0",
                   "csrf": "x", "is_saml": "false"},
         "team_members": []},
        {"id": "s2", "props": {"type": "UserAccessToken", "user_access_token_id": "t1"}}
    ]))
    .unwrap();
    assert_eq!(sessions[0].props["browser"], "Chrome/120.0");
    assert!(!sessions[0].is_access_token());
    assert!(sessions[1].is_access_token());
    let tokens: Vec<UserAccessToken> = serde_json::from_value(serde_json::json!([
        {"id": "t1", "user_id": "u", "description": "CI", "is_active": true}
    ]))
    .unwrap();
    assert_eq!(tokens[0].description, "CI");
}

#[test]
fn secrets_never_show_in_debug() {
    let created: CreatedAccessToken = serde_json::from_value(serde_json::json!(
        {"id": "t1", "token": "s3cr3t-token", "user_id": "u", "description": "CI", "is_active": true}
    ))
    .unwrap();
    assert_eq!(created.token.expose(), "s3cr3t-token");
    assert!(!format!("{created:?}").contains("s3cr3t"));
    let mfa: MfaSecret =
        serde_json::from_value(serde_json::json!({"secret": "JBSWY3DP", "qr_code": "iVBOR"}))
            .unwrap();
    assert!(!format!("{mfa:?}").contains("JBSW"));
}
