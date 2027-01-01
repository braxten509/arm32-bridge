//! Own tests for web-game URL scheme translation and staged request-body joining.
//!
//! Run inside `ios-run own-tests` (`feature = "own_tests"`). Uses `super::{bodies, rewriting,
//! schemes}` without any sleeping, waiting, or network access.
//!
//! Main parts, in order: the reversible own-scheme URL/HTML/CSP test and the staged request-body test.

use super::{bodies, rewriting, schemes};

/// Verifies lossless round-trip mapping for own schemes (ports, case, empty/opaque hosts, CSS, HTML, CSP, JS).
#[own_test]
fn own_scheme_virtual_address_round_trip() {
    let own = vec!["capacitor".to_string(), "my-app+1.0".to_string(), "ionic".to_string()];
    let cases = [
        "capacitor://localhost/index.html?lang=en#top",
        "capacitor://MyGame.Local:8443/assets/Map.json?v=2",
        "ionic:///www/app.js",
        "my-app+1.0://host.local:9000/data",
        "my-app+1.0:opaque/path?a=1",
        "my-app+1.0:/single/slash",
    ];
    for original in cases {
        let mapped = schemes::to_virtual(original, &own);
        assert!(
            mapped.starts_with("https://") && schemes::is_virtual(&mapped),
            "expected private https virtual address for {original}, got {mapped}"
        );
        assert_eq!(
            schemes::from_virtual(&mapped),
            original,
            "round trip mismatch for {original} via {mapped}"
        );
    }
    assert_eq!(
        schemes::to_virtual("https://example.com/a", &own),
        "https://example.com/a",
        "built-in https must not be translated"
    );
    assert_eq!(
        schemes::to_virtual("file:///app/index.html", &own),
        "file:///app/index.html",
        "file URLs must stay file://"
    );
    let virtual_origin = schemes::to_virtual("capacitor://localhost", &own);
    assert_eq!(
        schemes::translate_request_origin(&virtual_origin),
        "capacitor://localhost"
    );
    assert_eq!(
        schemes::translate_allow_origin("capacitor://localhost", &own),
        virtual_origin
    );
    let css = "body { background: url('capacitor://localhost/bg.png'); }";
    let rewritten_css = schemes::rewrite_css_urls(css, &own);
    assert!(
        rewritten_css.contains(&format!("{virtual_origin}/bg.png")),
        "expected CSS url() to be rewritten, got {rewritten_css}"
    );
    let csp = rewriting::rewrite_csp("default-src 'self' capacitor:; connect-src capacitor://localhost", &own);
    assert!(
        csp.contains("https://*.capacitor.gamebridge.invalid") && csp.contains(&virtual_origin),
        "expected CSP to permit virtual host, got {csp}"
    );
    let html = "<head><script type=\"module\" src=\"capacitor://localhost/main.js\"></script></head>";
    let rewritten_html = rewriting::rewrite_html(html, &own, true);
    assert!(
        rewritten_html.contains(&format!("{virtual_origin}/main.js")) && rewritten_html.contains("name=\"referrer\""),
        "expected HTML attribute and referrer meta rewrite, got {rewritten_html}"
    );
    let script = "import x from 'capacitor://localhost/a.js'; const y = import('capacitor://localhost/b.js');";
    let rewritten_js = rewriting::rewrite_js_imports(script, &own);
    assert!(
        rewritten_js.contains(&format!("{virtual_origin}/a.js"))
            && rewritten_js.contains(&format!("{virtual_origin}/b.js")),
        "expected static and literal dynamic JS imports to rewrite, got {rewritten_js}"
    );
}

/// Verifies staged POST bodies join cleanly by server ID (stripping the header), by origin-matched
/// fallback, and wake immediately on refusal without blocking.
#[own_test]
fn staged_request_body_joins_by_header_and_fallback() {
    let token = 900_001;
    bodies::page_opened(token);
    let payload = b"{\"save\":42}".to_vec();
    let origin = "https://localhost.h0.capacitor.gamebridge.invalid".to_string();
    let url = format!("{origin}/api/save");
    assert!(bodies::stage_body(
        token,
        7,
        101,
        origin.clone(),
        "POST".to_string(),
        url.clone(),
        "application/json".to_string(),
        payload.clone(),
    ));
    let mut headers = vec![
        ("Accept".to_string(), "application/json".to_string()),
        (bodies::BODY_ID_HEADER.to_string(), "7".to_string()),
    ];
    let joined = match bodies::take_body_and_clean_headers(token, "POST", &url, Some(&origin), &mut headers) {
        bodies::BodyOutcome::Found { bytes, .. } => bytes,
        _ => panic!("expected staged body by header ID"),
    };
    assert_eq!(joined, payload);
    assert!(
        !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(bodies::BODY_ID_HEADER)),
        "internal body-id header must be stripped before reaching the handler"
    );
    assert!(
        headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("Content-Type") && value == "application/json"),
        "missing Content-Type should be filled from staged body"
    );

    // Headerless fallback matches by (method, URL, origin).
    let form_bytes = b"player=hero&level=3".to_vec();
    let form_url = format!("{origin}/submit");
    assert!(bodies::stage_body(
        token,
        8,
        101,
        origin.clone(),
        "POST".to_string(),
        format!("{form_url}#frag"),
        "application/x-www-form-urlencoded".to_string(),
        form_bytes.clone(),
    ));
    let mut form_headers = Vec::new();
    let form_joined =
        match bodies::take_body_and_clean_headers(token, "POST", &form_url, Some(&origin), &mut form_headers) {
            bodies::BodyOutcome::Found { bytes, .. } => bytes,
            _ => panic!("expected staged body by origin-matched fallback"),
        };
    assert_eq!(form_joined, form_bytes);

    // Refused upload returns Refused immediately.
    bodies::refuse_body(token, 9);
    let mut refused_headers = vec![(bodies::BODY_ID_HEADER.to_string(), "9".to_string())];
    assert!(matches!(
        bodies::take_body_and_clean_headers(token, "POST", &url, Some(&origin), &mut refused_headers),
        bodies::BodyOutcome::Refused
    ));
    bodies::clear_bodies(token);
}
