#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Users, groups, group module permissions and the event log.

mod common;

use axum::http::StatusCode;
use bystrex_db::{groups, users};
use common::{enc, TestSite, PASSWORD};

#[tokio::test]
async fn admin_creates_edits_and_deactivates_users() {
    let site = TestSite::new().await;
    let me = site.user("boss", &[groups::ADMINS]).await;
    let mut client = site.login("boss").await;

    let form = client.get("/bitrix/admin/user_edit.php").await;
    assert!(form.body.contains("New user"));
    assert!(form.body.contains("Administrators"));

    let short = client
        .submit(
            "/bitrix/admin/user_edit.php",
            "LOGIN=ab&NEW_PASSWORD=123&NEW_PASSWORD_CONFIRM=123&save=Y",
        )
        .await;
    assert_eq!(short.status, StatusCode::OK);
    assert!(short
        .body
        .contains("The login must be at least 3 characters."));
    assert!(short
        .body
        .contains("The password must be at least 6 characters."));

    let taken = client
        .submit(
            "/bitrix/admin/user_edit.php",
            "LOGIN=BOSS&NEW_PASSWORD=secret1&NEW_PASSWORD_CONFIRM=secret1&save=Y",
        )
        .await;
    assert!(taken.body.contains("already exists"));

    let created = client
        .submit(
            "/bitrix/admin/user_edit.php",
            &format!(
                "ACTIVE=Y&LOGIN=anna&EMAIL=anna%40example.com&NAME={}&NEW_PASSWORD=secret1&NEW_PASSWORD_CONFIRM=secret1&GROUP_ID%5B%5D=1&GROUP_TO%5B1%5D=31.12.2099&save=Y",
                enc("Anna")
            ),
        )
        .await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.body);
    let anna = users::credentials(&site.db, "anna")
        .await
        .unwrap()
        .unwrap()
        .id;
    let members = users::memberships(&site.db, anna).await.unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].active_to.as_deref(), Some("31.12.2099"));

    let list = client.get("/bitrix/admin/user_admin.php?find=anna").await;
    assert!(list.body.contains("anna@example.com"));
    assert!(!list.body.contains("boss@example.com"));

    // Anna's new session is closed when she is deactivated.
    let mut anna_client = site.client();
    anna_client
        .post(
            "/bitrix/admin/",
            "AUTH_FORM=Y&USER_LOGIN=anna&USER_PASSWORD=secret1",
        )
        .await;
    assert_eq!(
        anna_client.get("/bitrix/admin/").await.status,
        StatusCode::OK
    );
    client.get("/bitrix/admin/user_admin.php").await;
    let off = client
        .submit(
            "/bitrix/admin/user_admin.php",
            &format!("row_action=deactivate:{anna}"),
        )
        .await;
    assert_eq!(off.status, StatusCode::SEE_OTHER);
    assert!(anna_client
        .get("/bitrix/admin/")
        .await
        .body
        .contains("name=\"USER_LOGIN\""));

    // You cannot deactivate or delete yourself.
    let own = client
        .submit(
            "/bitrix/admin/user_admin.php",
            &format!("row_action=delete:{me}"),
        )
        .await;
    assert_eq!(own.status, StatusCode::OK);
    assert!(own
        .body
        .contains("You cannot deactivate or delete your own account."));
    assert!(users::by_id(&site.db, me).await.unwrap().is_some());

    client.get("/bitrix/admin/user_admin.php").await;
    client
        .submit(
            "/bitrix/admin/user_admin.php",
            &format!("action=delete&ID={anna}"),
        )
        .await;
    assert!(users::by_id(&site.db, anna).await.unwrap().is_none());
}

#[tokio::test]
async fn profile_only_user_edits_own_profile() {
    let site = TestSite::new().await;
    let group = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Authors".into(),
            active: true,
            sort: 100,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, group, &[("main".into(), "P".into())])
        .await
        .unwrap();
    let me = site.user("author", &[group]).await;
    let other = site.user("other", &[]).await;
    let mut client = site.login("author").await;

    assert_eq!(
        client.get("/bitrix/admin/user_admin.php").await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(&format!("/bitrix/admin/user_edit.php?ID={other}"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let own = client
        .get(&format!("/bitrix/admin/user_edit.php?ID={me}"))
        .await;
    assert_eq!(own.status, StatusCode::OK);
    assert!(
        !own.body.contains("GROUP_ID[]"),
        "only an administrator changes groups"
    );

    let saved = client
        .submit(
            &format!("/bitrix/admin/user_edit.php?ID={me}"),
            &format!(
                "LOGIN=author&EMAIL=author%40example.com&NAME={}&ACTIVE=Y&GROUP_ID%5B%5D=1&save=Y",
                enc("Author")
            ),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert_eq!(
        users::by_id(&site.db, me).await.unwrap().unwrap().name,
        "Author"
    );
    assert_eq!(
        users::active_groups(&site.db, me).await.unwrap(),
        vec![groups::EVERYONE, group]
    );
}

#[tokio::test]
async fn groups_with_module_rights() {
    let site = TestSite::new().await;
    site.user("boss", &[groups::ADMINS]).await;
    let mut client = site.login("boss").await;

    let list = client.get("/bitrix/admin/group_admin.php").await;
    assert!(list.body.contains("Administrators") && list.body.contains("All users"));

    let form = client.get("/bitrix/admin/group_edit.php?ID=1").await;
    assert!(form.body.contains("not configurable"));

    let empty = client
        .submit("/bitrix/admin/group_edit.php", "NAME=&ACTIVE=Y&save=Y")
        .await;
    assert!(empty.body.contains("The group name is not specified."));

    let created = client
        .submit(
            "/bitrix/admin/group_edit.php",
            &format!(
                "ACTIVE=Y&C_SORT=50&NAME={}&STRING_ID=content&RIGHTS%5Bmain%5D=R&RIGHTS%5Biblock%5D=W&save=Y",
                enc("Content managers")
            ),
        )
        .await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.body);
    let group = groups::list(&site.db)
        .await
        .unwrap()
        .into_iter()
        .find(|g| g.code.as_deref() == Some("content"))
        .unwrap();
    assert_eq!(
        groups::module_letter(&site.db, &[group.id], "iblock")
            .await
            .unwrap(),
        'W'
    );

    // Group permissions apply: a member sees users and all infoblocks but does not change users.
    site.user("cm", &[group.id]).await;
    let mut cm = site.login("cm").await;
    let users_page = cm.get("/bitrix/admin/user_admin.php").await;
    assert_eq!(users_page.status, StatusCode::OK);
    assert!(!users_page.body.contains("Add user"));
    assert!(cm.get("/bitrix/admin/").await.body.contains("Services"));

    let dup = client
        .submit(
            "/bitrix/admin/group_edit.php",
            "NAME=Copy&STRING_ID=content&save=Y",
        )
        .await;
    assert!(dup.body.contains("already exists"));

    client.get("/bitrix/admin/group_admin.php").await;
    let system = client
        .submit("/bitrix/admin/group_admin.php", "action=delete&ID=1&ID=2")
        .await;
    assert!(system
        .body
        .contains("The system group &quot;Administrators&quot; cannot be deleted."));
    client.get("/bitrix/admin/group_admin.php").await;
    client
        .submit(
            "/bitrix/admin/group_admin.php",
            &format!("row_action=delete:{}", group.id),
        )
        .await;
    assert!(groups::by_id(&site.db, group.id).await.unwrap().is_none());

    let log = client.get("/bitrix/admin/event_log.php").await;
    assert!(log.body.contains("group.add") && log.body.contains("group.delete"));
}

/// Attack: someone else's open session. Without the current password neither the password,
/// nor the e-mail (it is used to recover the password), nor the login can be changed; guessing
/// the current password is limited.
#[tokio::test]
async fn own_credentials_need_current_password() {
    let site = TestSite::new().await;
    let me = site.user("boss", &[groups::ADMINS]).await;
    let mut client = site.login("boss").await;
    let url = format!("/bitrix/admin/user_edit.php?ID={me}");
    let form = |extra: &str| {
        format!("LOGIN=boss&EMAIL=boss%40example.com&ACTIVE=Y&GROUP_ID%5B%5D=1{extra}&save=Y")
    };
    let check = |password: &str| {
        let password = password.to_owned();
        let db = site.db.clone();
        async move {
            let hash = users::credentials(&db, "boss")
                .await
                .unwrap()
                .unwrap()
                .password_hash;
            bystrex_admin::auth::verify_password(&password, &hash)
        }
    };

    let page = client.get(&url).await;
    assert!(
        page.body.contains("name=\"CURRENT_PASSWORD\""),
        "{}",
        page.body
    );

    let stolen = client
        .submit(
            &url,
            &form("&NEW_PASSWORD=hijack-1&NEW_PASSWORD_CONFIRM=hijack-1"),
        )
        .await;
    assert_eq!(stolen.status, StatusCode::OK);
    assert!(
        stolen.body.contains("enter the correct current password"),
        "{}",
        stolen.body
    );
    assert!(check(PASSWORD).await, "the password did not change");

    let email = client
        .submit(
            &url,
            "LOGIN=boss&EMAIL=attacker%40evil.test&ACTIVE=Y&GROUP_ID%5B%5D=1&save=Y",
        )
        .await;
    assert_eq!(email.status, StatusCode::OK);
    let row = users::by_id(&site.db, me).await.unwrap().unwrap();
    assert_eq!(row.email, "boss@example.com");

    // The name changes without a password.
    let name = client.submit(&url, &form("&NAME=Boss")).await;
    assert_eq!(name.status, StatusCode::SEE_OTHER, "{}", name.body);

    let ok = client
        .submit(
            &url,
            &form(&format!(
                "&CURRENT_PASSWORD={}&NEW_PASSWORD=new-secret-1&NEW_PASSWORD_CONFIRM=new-secret-1",
                enc(PASSWORD)
            )),
        )
        .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
    assert!(check("new-secret-1").await);

    // Two failures above and three more: guessing is closed even for the correct password.
    for _ in 0..3 {
        client
            .submit(
                &url,
                &form(
                    "&CURRENT_PASSWORD=guess&NEW_PASSWORD=hijack-1&NEW_PASSWORD_CONFIRM=hijack-1",
                ),
            )
            .await;
    }
    let locked = client
        .submit(
            &url,
            &form("&CURRENT_PASSWORD=new-secret-1&NEW_PASSWORD=hijack-1&NEW_PASSWORD_CONFIRM=hijack-1"),
        )
        .await;
    assert!(
        locked.body.contains("Too many wrong attempts"),
        "{}",
        locked.body
    );
    assert!(check("new-secret-1").await);
}
