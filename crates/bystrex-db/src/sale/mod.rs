//! "Shop" module data: basket owners and basket rows. The tables are created only
//! when the module is enabled (`modules.shop`), by [`ensure`]; the module needs
//! the catalog tables, which [`ensure`] creates first.

use crate::error::DbError;
use crate::pool::Db;

pub mod basket;
mod basket_price;
pub mod coupon;
pub mod delivery;
pub mod discount;
pub mod exchange_1c;
pub mod order;
pub mod order_admin;
pub mod payment;

pub use basket::{AddError, Basket, Item};
pub use order::{Buyer, Order, OrderError, OrderLine};

/// Module migrations by version. Applied in order and once.
const MIGRATIONS: &[(i64, &str)] = &[
    (1, V1),
    (2, V2),
    (3, V3),
    (4, V4),
    (5, payment::SCHEMA),
    (6, delivery::SCHEMA),
    (7, delivery::SHIPMENT),
    (8, exchange_1c::SCHEMA),
];

/// A basket owner (`FUSER` in Bitrix terms): a guest by the cookie token hash, or a
/// user. On login the guest basket is merged into the user's and the guest owner deleted.
const V1: &str = r#"
CREATE TABLE sale_fusers (
    -- AUTOINCREMENT: a deleted owner's id is never given to another visitor.
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash TEXT UNIQUE,
    user_id    INTEGER UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE sale_basket (
    id          INTEGER PRIMARY KEY,
    fuser_id    INTEGER NOT NULL REFERENCES sale_fusers(id) ON DELETE CASCADE,
    element_id  INTEGER NOT NULL REFERENCES elements(id) ON DELETE CASCADE,
    props       TEXT NOT NULL DEFAULT '',
    quantity_e4 INTEGER NOT NULL,
    delay       INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE UNIQUE INDEX sale_basket_line ON sale_basket(fuser_id, element_id, props);
"#;

/// Orders (`b_sale_order` in Bitrix terms) with buyer fields and lines that
/// keep the name and price of the moment of ordering: a later catalog change
/// does not change an order.
const V2: &str = r#"
CREATE TABLE sale_orders (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    fuser_id   INTEGER REFERENCES sale_fusers(id) ON DELETE SET NULL,
    user_id    INTEGER REFERENCES users(id) ON DELETE SET NULL,
    status     TEXT NOT NULL DEFAULT 'N',
    currency   TEXT NOT NULL,
    price      INTEGER NOT NULL,
    paid       INTEGER NOT NULL DEFAULT 0,
    canceled   INTEGER NOT NULL DEFAULT 0,
    name       TEXT NOT NULL,
    email      TEXT NOT NULL,
    phone      TEXT NOT NULL DEFAULT '',
    address    TEXT NOT NULL DEFAULT '',
    comment    TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX sale_orders_fuser ON sale_orders(fuser_id);
CREATE INDEX sale_orders_user ON sale_orders(user_id);
CREATE TABLE sale_order_lines (
    id          INTEGER PRIMARY KEY,
    order_id    INTEGER NOT NULL REFERENCES sale_orders(id) ON DELETE CASCADE,
    element_id  INTEGER REFERENCES elements(id) ON DELETE SET NULL,
    name        TEXT NOT NULL,
    props       TEXT NOT NULL DEFAULT '',
    price       INTEGER NOT NULL,
    quantity_e4 INTEGER NOT NULL,
    sum         INTEGER NOT NULL
);
CREATE INDEX sale_order_lines_order ON sale_order_lines(order_id);
"#;

/// The new order mail event (`SALE_NEW_ORDER` in Bitrix): a letter to the buyer
/// and one to the shop.
const V3: &str = r#"
INSERT OR IGNORE INTO mail_event_types (code, name, description, sort) VALUES
    ('SALE_NEW_ORDER', 'New order',
     '#ORDER_ID# — order number
#ORDER_DATE# — order date
#ORDER_USER# — buyer name
#PRICE# — order sum
#EMAIL# — buyer e-mail
#ORDER_LIST# — ordered products
#SALE_EMAIL# — shop e-mail', 400);
INSERT INTO mail_templates (event_code, email_from, email_to, subject, body)
SELECT 'SALE_NEW_ORDER', '#DEFAULT_EMAIL_FROM#', '#EMAIL#',
       '#SITE_NAME#: order No. #ORDER_ID# is placed',
       'Hello, #ORDER_USER#!

Your order No. #ORDER_ID# of #ORDER_DATE# is placed.

#ORDER_LIST#

Total: #PRICE#

We will contact you to confirm the order.'
WHERE NOT EXISTS (SELECT 1 FROM mail_templates WHERE event_code = 'SALE_NEW_ORDER');
INSERT INTO mail_templates (event_code, email_from, email_to, subject, body)
SELECT 'SALE_NEW_ORDER', '#DEFAULT_EMAIL_FROM#', '#DEFAULT_EMAIL_FROM#',
       '#SITE_NAME#: new order No. #ORDER_ID#',
       'Order No. #ORDER_ID# of #ORDER_DATE#
Buyer: #ORDER_USER#, #EMAIL#

#ORDER_LIST#

Total: #PRICE#'
WHERE (SELECT COUNT(*) FROM mail_templates WHERE event_code = 'SALE_NEW_ORDER') = 1;
"#;

/// Basket rules (`b_sale_discount`) and their coupons. A rule with
/// `coupon_only` works only while one of its coupons is in the basket.
const V4: &str = r#"
CREATE TABLE sale_discounts (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    active      INTEGER NOT NULL DEFAULT 1,
    priority    INTEGER NOT NULL DEFAULT 1,
    sort        INTEGER NOT NULL DEFAULT 100,
    last        INTEGER NOT NULL DEFAULT 0,
    action      TEXT NOT NULL CHECK (action IN
                  ('percent', 'per_unit', 'per_set', 'set_price', 'markup', 'markup_unit')),
    value       INTEGER NOT NULL,
    to_zero     INTEGER NOT NULL DEFAULT 0,
    max_unit    INTEGER,
    min_total   INTEGER,
    active_from TEXT,
    active_to   TEXT,
    coupon_only INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE sale_coupons (
    id          INTEGER PRIMARY KEY,
    discount_id INTEGER NOT NULL REFERENCES sale_discounts(id) ON DELETE CASCADE,
    coupon      TEXT NOT NULL UNIQUE,
    kind        TEXT NOT NULL CHECK (kind IN ('position', 'order', 'multi')),
    active      INTEGER NOT NULL DEFAULT 1,
    active_from TEXT,
    active_to   TEXT,
    max_use     INTEGER,
    used        INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE sale_basket_coupons (
    fuser_id  INTEGER NOT NULL REFERENCES sale_fusers(id) ON DELETE CASCADE,
    coupon_id INTEGER NOT NULL REFERENCES sale_coupons(id) ON DELETE CASCADE,
    PRIMARY KEY (fuser_id, coupon_id)
) WITHOUT ROWID;
"#;

/// Creates and updates the module tables. A repeated call changes nothing.
pub async fn ensure(db: &Db) -> Result<(), DbError> {
    crate::catalog::ensure(db).await?;
    crate::migrations::apply_module(db, "sale", MIGRATIONS).await
}
