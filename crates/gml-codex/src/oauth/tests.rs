use super::*;

#[test]
fn pkce_challenge_matches_known_vector() {
    // RFC 7636 Appendix B test vector.
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let challenge = code_challenge(verifier);
    assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
}

#[test]
fn pkce_verifier_is_url_safe_no_pad() {
    let v = random_url_token(32);
    assert!(!v.contains('='));
    assert!(!v.contains('+'));
    assert!(!v.contains('/'));
    // 32 bytes base64url no-pad -> 43 chars.
    assert_eq!(v.chars().count(), 43);
    // distinct across calls
    assert_ne!(random_url_token(32), random_url_token(32));
}

#[test]
fn challenge_is_base64url_no_pad_of_sha256() {
    let v = "test-verifier";
    let c = code_challenge(v);
    assert!(!c.contains('='));
    // sha256 -> 32 bytes -> 43 base64url chars
    assert_eq!(c.chars().count(), 43);
}

#[test]
fn credential_to_dict_key_order_and_type_key() {
    let c = CodexCredential {
        access_token: "atk".into(),
        refresh_token: "rtk".into(),
        id_token: Some("idt".into()),
        expires_at: Some(123),
        account_id: Some("acc".into()),
        credential_type: CodexCredential::DEFAULT_TYPE.into(),
    };
    let s = serde_json::to_string(&Value::Object(c.to_dict())).unwrap();
    assert_eq!(
        s,
        r#"{"type":"openai_codex_oauth","access_token":"atk","refresh_token":"rtk","id_token":"idt","expires_at":123,"account_id":"acc"}"#
    );
}

#[test]
fn credential_roundtrip_from_dict() {
    let json = r#"{"type":"openai_codex_oauth","access_token":"a","refresh_token":"r","id_token":null,"expires_at":null,"account_id":null}"#;
    let v: Value = serde_json::from_str(json).unwrap();
    let c = CodexCredential::from_dict(v.as_object().unwrap());
    assert_eq!(c.access_token, "a");
    assert_eq!(c.refresh_token, "r");
    assert_eq!(c.id_token, None);
    assert_eq!(c.expires_at, None);
    assert_eq!(c.account_id, None);
    assert_eq!(c.credential_type, "openai_codex_oauth");
}

#[test]
fn from_dict_credential_type_fallback() {
    // type/credential_type absent -> default.
    let v: Value = serde_json::json!({"access_token": "x", "refresh_token": "y"});
    let c = CodexCredential::from_dict(v.as_object().unwrap());
    assert_eq!(c.credential_type, "openai_codex_oauth");
    // credential_type key used when type absent
    let v2: Value = serde_json::json!({"access_token": "x", "credential_type": "custom"});
    let c2 = CodexCredential::from_dict(v2.as_object().unwrap());
    assert_eq!(c2.credential_type, "custom");
}

#[test]
fn account_id_from_jwt_top_level_claim() {
    // header.payload.signature with payload {"chatgpt_account_id":"acc-1"}
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(r#"{"chatgpt_account_id":"acc-1"}"#);
    let token = format!("h.{payload}.s");
    assert_eq!(
        account_id_from_tokens(Some(&token), None),
        Some("acc-1".to_string())
    );
}

#[test]
fn account_id_from_jwt_nested_claim() {
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(r#"{"https://api.openai.com/auth":{"chatgpt_account_id":"nested"}}"#);
    let token = format!("h.{payload}.s");
    assert_eq!(
        account_id_from_tokens(None, Some(&token)),
        Some("nested".to_string())
    );
}

#[test]
fn account_id_none_when_absent() {
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"sub":"x"}"#);
    let token = format!("h.{payload}.s");
    assert_eq!(account_id_from_tokens(Some(&token), None), None);
    assert_eq!(account_id_from_tokens(None, None), None);
}

#[test]
fn near_expiry_logic() {
    let mut c = CodexCredential {
        access_token: "a".into(),
        refresh_token: "r".into(),
        id_token: None,
        expires_at: None,
        account_id: None,
        credential_type: CodexCredential::DEFAULT_TYPE.into(),
    };
    // None -> never near expiry
    assert!(!is_near_expiry(&c));
    // far future -> not near
    c.expires_at = Some(now_ms() + 60 * 60 * 1000);
    assert!(!is_near_expiry(&c));
    // within margin -> near
    c.expires_at = Some(now_ms() + 60 * 1000);
    assert!(is_near_expiry(&c));
    // already past -> near
    c.expires_at = Some(now_ms() - 1000);
    assert!(is_near_expiry(&c));
}

#[test]
fn authorize_url_param_order() {
    let cfg = Config::from_env();
    let url = authorize_url(&cfg, "http://localhost:1455/auth/callback", "CH", "ST");
    assert!(
        url.starts_with("https://auth.openai.com/oauth/authorize?response_type=code&client_id=")
    );
    // redirect_uri quoted with quote_plus
    assert!(url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback"));
    assert!(url.contains("code_challenge=CH"));
    assert!(url.contains("code_challenge_method=S256"));
    assert!(url.contains("id_token_add_organizations=true"));
    assert!(url.contains("codex_cli_simplified_flow=true"));
    assert!(url.contains("&state=ST&"));
    assert!(url.ends_with(&format!("&originator={}", cfg.codex_originator)));
}

#[test]
fn parse_callback_success() {
    let (cb, err) = parse_callback("/auth/callback?code=abc&state=xyz");
    assert!(err.is_none());
    let cb = cb.unwrap();
    assert_eq!(cb.code, "abc");
    assert_eq!(cb.state, "xyz");
}

#[test]
fn parse_callback_errors() {
    assert_eq!(
        parse_callback("/wrong?code=a&state=b").1.as_deref(),
        Some("Unexpected OAuth callback path")
    );
    assert_eq!(
        parse_callback("/auth/callback?error=denied").1.as_deref(),
        Some("Codex OAuth rejected authorization")
    );
    assert_eq!(
        parse_callback("/auth/callback?state=b").1.as_deref(),
        Some("OAuth callback has no code")
    );
    assert_eq!(
        parse_callback("/auth/callback?code=a").1.as_deref(),
        Some("OAuth callback has no state")
    );
}

#[test]
fn callback_html_is_localized() {
    let ok = callback_html(true, CallbackUiLocale::Russian);
    assert!(ok.contains("Codex авторизован. Можно закрыть вкладку и вернуться в TaleShift."));
    assert!(ok.contains("<html lang=\"ru\">"));
    let bad = callback_html(false, CallbackUiLocale::Russian);
    assert!(bad.contains("Авторизация Codex не удалась. Вернись в TaleShift и попробуй снова."));

    let en = callback_html(true, CallbackUiLocale::English);
    assert!(en.contains("Codex is connected. You can close this tab and return to TaleShift."));
    assert!(en.contains("<html lang=\"en\">"));
}

#[test]
fn baseline_oauth_messages_are_english() {
    assert_eq!(STATUS_NOT_CONNECTED, "Codex OAuth is not connected");
    assert_eq!(STATUS_CONNECTED, "Codex OAuth is connected");
    assert_eq!(
        CONNECT_REQUIRED,
        "Codex OAuth is not connected. Connect Codex in the app."
    );
}

#[test]
fn callback_locale_follows_accept_language_quality() {
    assert_eq!(
        callback_ui_locale_from_header("en-US,en;q=0.9,ru;q=0.8"),
        CallbackUiLocale::English
    );
    assert_eq!(
        callback_ui_locale_from_header("en;q=0.4,ru-RU;q=0.9"),
        CallbackUiLocale::Russian
    );
    assert_eq!(
        callback_ui_locale_from_header("de-DE,de;q=0.9"),
        CallbackUiLocale::Russian
    );
}

#[test]
fn requested_callback_locale_overrides_browser_locale() {
    let headers = [tiny_http::Header::from_bytes("Accept-Language", "ru-RU").unwrap()];
    assert_eq!(
        resolve_callback_ui_locale(Some(CallbackUiLocale::English), &headers),
        CallbackUiLocale::English
    );
    assert_eq!(
        callback_ui_locale_from_language_tag("en-US"),
        Some(CallbackUiLocale::English)
    );
}
