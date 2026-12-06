#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Webhook sending: the signature checks out, and an address in the internal
//! network (loopback, private, cloud metadata) is not contacted.

mod common;
mod shop;

use std::net::IpAddr;

use bystrex_db::webhooks::{self, delivery};
use bystrex_web::webhooks::{check, hmac_sha256, is_internal, signature, AddressError};
use serde_json::json;
use shop::shop;

#[test]
fn hmac_matches_rfc_4231() {
    let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    let long_key = [0xaa_u8; 131];
    let mac = hmac_sha256(
        &long_key,
        b"Test Using Larger Than Block-Size Key - Hash Key First",
    );
    let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
    let sig = signature("s", 1_700_000_000, "{}");
    assert!(sig.starts_with("t=1700000000,v1=") && sig.len() == "t=1700000000,v1=".len() + 64);
    assert_ne!(
        sig,
        signature("s", 1_700_000_000, "{ }"),
        "the body is signed"
    );
}

#[test]
fn internal_addresses_are_recognised() {
    for ip in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "fd00::1",
        "fe80::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
    ] {
        assert!(is_internal(ip.parse().unwrap()), "{ip}");
    }
    for ip in ["1.1.1.1", "77.88.55.80", "2a00:1450:4010::66"] {
        assert!(!is_internal(ip.parse().unwrap()), "{ip}");
    }
}

#[tokio::test]
async fn addresses_are_checked_before_saving() {
    assert_eq!(
        check("http://1.1.1.1/", &[]).await,
        Err(AddressError::NotHttps)
    );
    assert_eq!(
        check("https://u:p@1.1.1.1/", &[]).await,
        Err(AddressError::Invalid)
    );
    assert!(matches!(
        check("https://169.254.169.254/latest/", &[]).await,
        Err(AddressError::Internal(_))
    ));
    assert!(matches!(
        check("https://[::ffff:10.0.0.1]/", &[]).await,
        Err(AddressError::Internal(_))
    ));
    assert!(matches!(
        check("https://localhost/", &[]).await,
        Err(AddressError::Internal(_))
    ));
    // Decimal and short forms of 127.0.0.1 parse to the same address.
    assert!(matches!(
        check("https://2130706433/", &[]).await,
        Err(AddressError::Internal(_))
    ));
    assert!(matches!(
        check("https://127.1/", &[]).await,
        Err(AddressError::Internal(_))
    ));
    let allowed: IpAddr = "10.0.0.5".parse().unwrap();
    assert!(check("https://10.0.0.5:8443/hook", &[allowed])
        .await
        .is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_internal_address_is_not_contacted() {
    let (site, state, _, _) = shop().await;
    // Saved before the rule, or the name now resolves inside: refused at sending.
    let hook = webhooks::add(
        &site.db,
        "https://127.0.0.1:9/hook",
        &["order.paid"],
        false,
        "s",
    )
    .await
    .unwrap();
    delivery::enqueue(
        &site.db,
        "order.paid",
        "order:1",
        &json!({"id": 1}),
        &json!({}),
    )
    .await
    .unwrap();
    assert_eq!(state.run_webhooks().await, 1);
    let log = delivery::log(&site.db, hook, 10).await.unwrap();
    assert_eq!(log[0].status, "pending");
    assert_eq!(log[0].attempts, 1);
    assert_eq!(log[0].code, None);
    assert!(log[0]
        .response
        .as_deref()
        .unwrap_or_default()
        .contains("internal network"));
}
