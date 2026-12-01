//! Core migration text by version.

pub(super) const V1: &str = r#"
CREATE TABLE iblocks (
    id          INTEGER PRIMARY KEY,
    code        TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL DEFAULT 'content',
    schema_json TEXT NOT NULL DEFAULT '{}',
    urls_key    TEXT NOT NULL DEFAULT ''
);

CREATE TABLE sections (
    id              INTEGER PRIMARY KEY,
    iblock_id       INTEGER NOT NULL REFERENCES iblocks(id) ON DELETE CASCADE,
    parent_id       INTEGER REFERENCES sections(id) ON DELETE SET NULL,
    xml_id          TEXT,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    sort            INTEGER NOT NULL DEFAULT 500,
    active          INTEGER NOT NULL DEFAULT 1,
    description     TEXT,
    code_path       TEXT NOT NULL DEFAULT '',
    url             TEXT,
    seo_title       TEXT,
    seo_description TEXT,
    seo_h1          TEXT
);
CREATE UNIQUE INDEX sections_xml_id ON sections(iblock_id, xml_id) WHERE xml_id IS NOT NULL;
CREATE INDEX sections_url ON sections(url);
CREATE INDEX sections_tree ON sections(iblock_id, parent_id, sort, id);

CREATE TABLE elements (
    id              INTEGER PRIMARY KEY,
    iblock_id       INTEGER NOT NULL REFERENCES iblocks(id) ON DELETE CASCADE,
    section_id      INTEGER REFERENCES sections(id) ON DELETE SET NULL,
    xml_id          TEXT,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    sort            INTEGER NOT NULL DEFAULT 500,
    active          INTEGER NOT NULL DEFAULT 1,
    active_from     TEXT,
    preview_text    TEXT,
    detail_text     TEXT,
    props           TEXT NOT NULL DEFAULT '{}',
    url             TEXT,
    seo_title       TEXT,
    seo_description TEXT,
    seo_h1          TEXT
);
CREATE UNIQUE INDEX elements_xml_id ON elements(iblock_id, xml_id) WHERE xml_id IS NOT NULL;
CREATE INDEX elements_url ON elements(url);
CREATE INDEX elements_list ON elements(iblock_id, active, active_from DESC, sort, id);
CREATE INDEX elements_section ON elements(section_id);

CREATE TABLE legacy_paths (
    site      TEXT NOT NULL DEFAULT '',
    path      TEXT NOT NULL,
    kind      TEXT NOT NULL,
    entity_id INTEGER NOT NULL,
    PRIMARY KEY (site, path)
) WITHOUT ROWID;

CREATE TABLE redirects (
    id        INTEGER PRIMARY KEY,
    from_path TEXT NOT NULL UNIQUE,
    to_path   TEXT NOT NULL,
    code      INTEGER NOT NULL DEFAULT 301,
    is_prefix INTEGER NOT NULL DEFAULT 0
);
"#;

/// End of element activity.
pub(super) const V2: &str = "ALTER TABLE elements ADD COLUMN active_to TEXT;";

/// Queue of asynchronous `after:*` events: survives a process restart.
pub(super) const V3: &str = r#"
CREATE TABLE event_queue (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    payload    TEXT NOT NULL,
    attempts   INTEGER NOT NULL DEFAULT 0,
    run_at     TEXT NOT NULL DEFAULT (datetime('now')),
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    last_error TEXT,
    failed     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX event_queue_due ON event_queue(failed, run_at, id);
"#;

/// Additional element sections (the main one is `elements.section_id`)
/// and element creation and modification dates.
pub(super) const V4: &str = r#"
CREATE TABLE element_sections (
    element_id INTEGER NOT NULL REFERENCES elements(id) ON DELETE CASCADE,
    section_id INTEGER NOT NULL REFERENCES sections(id) ON DELETE CASCADE,
    PRIMARY KEY (element_id, section_id)
) WITHOUT ROWID;
CREATE INDEX element_sections_section ON element_sections(section_id, element_id);
ALTER TABLE elements ADD COLUMN created_at TEXT;
ALTER TABLE elements ADD COLUMN updated_at TEXT;
"#;

/// Users, groups, permissions, admin sessions and the event log.
/// Group IDs 1 and 2 are as in the previous system: "Administrators" and "All users".
pub(super) const V5: &str = r#"
CREATE TABLE access_groups (
    id          INTEGER PRIMARY KEY,
    code        TEXT UNIQUE,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    active      INTEGER NOT NULL DEFAULT 1,
    sort        INTEGER NOT NULL DEFAULT 100,
    updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
INSERT INTO access_groups (id, code, name, description, sort) VALUES
    (1, 'admin', 'Administrators', 'Full access to site management', 1),
    (2, 'everyone', 'All users', 'All visitors, including anonymous ones', 2);

CREATE TABLE users (
    id            INTEGER PRIMARY KEY,
    login         TEXT NOT NULL UNIQUE COLLATE NOCASE,
    email         TEXT NOT NULL DEFAULT '',
    password_hash TEXT NOT NULL DEFAULT '',
    name          TEXT NOT NULL DEFAULT '',
    last_name     TEXT NOT NULL DEFAULT '',
    second_name   TEXT NOT NULL DEFAULT '',
    active        INTEGER NOT NULL DEFAULT 1,
    blocked       INTEGER NOT NULL DEFAULT 0,
    xml_id        TEXT,
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at    TEXT NOT NULL DEFAULT (datetime('now')),
    last_login    TEXT
);

CREATE TABLE user_groups (
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    group_id    INTEGER NOT NULL REFERENCES access_groups(id) ON DELETE CASCADE,
    active_from TEXT,
    active_to   TEXT,
    PRIMARY KEY (user_id, group_id)
) WITHOUT ROWID;
CREATE INDEX user_groups_group ON user_groups(group_id, user_id);

CREATE TABLE module_rights (
    group_id INTEGER NOT NULL REFERENCES access_groups(id) ON DELETE CASCADE,
    module   TEXT NOT NULL,
    letter   TEXT NOT NULL,
    PRIMARY KEY (group_id, module)
) WITHOUT ROWID;

CREATE TABLE iblock_rights (
    iblock_id INTEGER NOT NULL REFERENCES iblocks(id) ON DELETE CASCADE,
    group_id  INTEGER NOT NULL REFERENCES access_groups(id) ON DELETE CASCADE,
    letter    TEXT NOT NULL,
    PRIMARY KEY (iblock_id, group_id)
) WITHOUT ROWID;

CREATE TABLE sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    csrf       TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    expires_at TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX sessions_user ON sessions(user_id);

CREATE TABLE event_log (
    id          INTEGER PRIMARY KEY,
    at          TEXT NOT NULL DEFAULT (datetime('now')),
    user_id     INTEGER,
    module      TEXT NOT NULL,
    action      TEXT NOT NULL,
    object_kind TEXT NOT NULL DEFAULT '',
    object_id   TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT ''
);
CREATE INDEX event_log_at ON event_log(at DESC, id DESC);
"#;

/// Mail and SMS events: types, templates and the send queue.
/// Type codes are as in the previous system; template texts are our own.
pub(super) const V6: &str = r#"
CREATE TABLE mail_event_types (
    code        TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    sort        INTEGER NOT NULL DEFAULT 100
) WITHOUT ROWID;

CREATE TABLE mail_templates (
    id         INTEGER PRIMARY KEY,
    event_code TEXT NOT NULL REFERENCES mail_event_types(code) ON UPDATE CASCADE ON DELETE CASCADE,
    kind       TEXT NOT NULL DEFAULT 'email' CHECK (kind IN ('email', 'sms')),
    active     INTEGER NOT NULL DEFAULT 1,
    email_from TEXT NOT NULL DEFAULT '',
    email_to   TEXT NOT NULL DEFAULT '',
    cc         TEXT NOT NULL DEFAULT '',
    bcc        TEXT NOT NULL DEFAULT '',
    subject    TEXT NOT NULL DEFAULT '',
    body       TEXT NOT NULL DEFAULT '',
    body_html  INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX mail_templates_event ON mail_templates(event_code, kind);

CREATE TABLE mail_events (
    id         INTEGER PRIMARY KEY,
    event_code TEXT NOT NULL,
    fields     TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'pending'
               CHECK (status IN ('pending', 'sent', 'partial', 'failed', 'no_template')),
    attempts   INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    run_at     TEXT NOT NULL DEFAULT (datetime('now')),
    sent_at    TEXT
);
CREATE INDEX mail_events_due ON mail_events(status, run_at);

INSERT INTO mail_event_types (code, name, description, sort) VALUES
    ('NEW_USER', 'New user',
     '#USER_ID# — user ID
#LOGIN# — login
#EMAIL# — e-mail
#NAME# — first name
#LAST_NAME# — last name', 100),
    ('USER_PASS_REQUEST', 'Password change request',
     '#USER_ID# — user ID
#LOGIN# — login
#EMAIL# — e-mail
#CHECKWORD# — check word for the password change', 200),
    ('FEEDBACK_FORM', 'Message from the feedback form',
     '#AUTHOR# — message author
#AUTHOR_EMAIL# — author e-mail
#TEXT# — message text
#EMAIL_TO# — recipient', 300);

INSERT INTO mail_templates (event_code, email_from, email_to, subject, body) VALUES
    ('NEW_USER', '#DEFAULT_EMAIL_FROM#', '#DEFAULT_EMAIL_FROM#',
     '#SITE_NAME#: new user #LOGIN#',
     'A user has registered on #SERVER_NAME#.

Login: #LOGIN#
Name: #NAME# #LAST_NAME#
E-mail: #EMAIL#
ID: #USER_ID#'),
    ('USER_PASS_REQUEST', '#DEFAULT_EMAIL_FROM#', '#EMAIL#',
     '#SITE_NAME#: password change',
     'Hello, #NAME#!

A password change was requested for the account #LOGIN# on #SERVER_NAME#.
Check word: #CHECKWORD#

If you did not request a password change, just delete this message.'),
    ('FEEDBACK_FORM', '#DEFAULT_EMAIL_FROM#', '#EMAIL_TO#',
     '#SITE_NAME#: message from the feedback form',
     'Author: #AUTHOR#
Author e-mail: #AUTHOR_EMAIL#

#TEXT#');
"#;

/// Web form results: the form description is in the file `forms/<code>.toml`.
pub(super) const V7: &str = r#"
CREATE TABLE form_results (
    id         INTEGER PRIMARY KEY,
    form_code  TEXT NOT NULL,
    data       TEXT NOT NULL,
    user_id    INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX form_results_form ON form_results(form_code, id);
"#;

/// Proactive protection: the block list of addresses and subnets.
pub(super) const V8: &str = r#"
CREATE TABLE security_stop_list (
    id         INTEGER PRIMARY KEY,
    net        TEXT NOT NULL,
    active     INTEGER NOT NULL DEFAULT 1,
    active_to  TEXT,
    note       TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
"#;

/// REST API keys: only the hash is stored; the key is shown once on issue.
pub(super) const V9: &str = r#"
CREATE TABLE api_keys (
    id           INTEGER PRIMARY KEY,
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name         TEXT NOT NULL DEFAULT '',
    key_hash     TEXT NOT NULL UNIQUE,
    prefix       TEXT NOT NULL,
    active       INTEGER NOT NULL DEFAULT 1,
    created_at   TEXT NOT NULL DEFAULT (datetime('now')),
    last_used_at TEXT
);
CREATE INDEX api_keys_user ON api_keys(user_id);
"#;

/// Media library: collections and files. The file lives in `data/upload/`; here are the path and hash.
pub(super) const V10: &str = r#"
CREATE TABLE media_collections (
    id          INTEGER PRIMARY KEY,
    parent_id   INTEGER REFERENCES media_collections(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    sort        INTEGER NOT NULL DEFAULT 500,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE media_items (
    id            INTEGER PRIMARY KEY,
    collection_id INTEGER REFERENCES media_collections(id) ON DELETE SET NULL,
    name          TEXT NOT NULL,
    path          TEXT NOT NULL,
    sha256        TEXT NOT NULL,
    size          INTEGER NOT NULL,
    mime          TEXT NOT NULL,
    kind          TEXT NOT NULL,
    width         INTEGER,
    height        INTEGER,
    description   TEXT NOT NULL DEFAULT '',
    keywords      TEXT NOT NULL DEFAULT '',
    user_id       INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX media_items_collection ON media_items(collection_id, id);
CREATE INDEX media_items_sha ON media_items(sha256);
"#;

/// Text type of the preview and detail text (`text`/`html`; empty means by content)
/// and element images as media library files, like `PREVIEW_PICTURE` in Bitrix.
pub(super) const V12: &str = r#"
ALTER TABLE elements ADD COLUMN preview_text_type TEXT;
ALTER TABLE elements ADD COLUMN detail_text_type TEXT;
ALTER TABLE elements ADD COLUMN preview_picture INTEGER REFERENCES media_items(id) ON DELETE SET NULL;
ALTER TABLE elements ADD COLUMN detail_picture INTEGER REFERENCES media_items(id) ON DELETE SET NULL;
"#;

/// Browsers the user has already logged in from: the per-login lockout after
/// failed attempts does not apply to them, so someone else's brute force does not lock out the owner.
pub(super) const V13: &str = r#"
CREATE TABLE login_devices (
    token_hash TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX login_devices_user ON login_devices(user_id);
"#;

/// Section modification time: the 1C exchange with `mode=deactivate` turns off sections
/// not updated since the exchange started. Earlier sections have it empty.
pub(super) const V14: &str = "ALTER TABLE sections ADD COLUMN updated_at TEXT;";

/// Lookup by symbolic code within an infoblock: addresses, the `CODE` filter, picking
/// a free code during the 1C exchange.
pub(super) const V15: &str = r#"
CREATE INDEX elements_code ON elements(iblock_id, code);
CREATE INDEX sections_code ON sections(iblock_id, code);
"#;

/// Element tags (`TAGS` in Bitrix): a string separated by a comma and a space.
pub(super) const V16: &str = "ALTER TABLE elements ADD COLUMN tags TEXT;";

/// Personal admin screen settings: columns, sorting and list page size,
/// per "user + screen" pair.
pub(super) const V17: &str = r#"
CREATE TABLE user_options (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    screen  TEXT NOT NULL,
    value   TEXT NOT NULL,
    PRIMARY KEY (user_id, screen)
) WITHOUT ROWID;
"#;

/// META KEYWORDS of an element and a section (the "SEO" tab).
pub(super) const V18: &str = r#"
ALTER TABLE elements ADD COLUMN seo_keywords TEXT;
ALTER TABLE sections ADD COLUMN seo_keywords TEXT;
"#;

/// Proactive filter: settings in one row and masks of excluded pages.
/// The filter is on right away: dangerous data is neutralized, attempts are logged.
pub(super) const V22: &str = r#"
CREATE TABLE security_filter (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    active   INTEGER NOT NULL DEFAULT 1,
    action   TEXT NOT NULL DEFAULT 'filter',
    stop     INTEGER NOT NULL DEFAULT 0,
    duration INTEGER NOT NULL DEFAULT 30,
    log      INTEGER NOT NULL DEFAULT 1
);
INSERT INTO security_filter (id) VALUES (1);
CREATE TABLE security_filter_masks (
    id   INTEGER PRIMARY KEY,
    mask TEXT NOT NULL
);
"#;
