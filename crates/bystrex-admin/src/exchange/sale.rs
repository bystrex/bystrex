//! Orders exchange: `1c_exchange.php?type=sale&mode=…`. 1C reads new and
//! changed orders (`query`), confirms them (`success`) and may send its own
//! changes back (`file`), which are accepted and not applied yet.
//! Permission: `W` of the shop module.

use bystrex_1c::exchange::{text, Reply};
use bystrex_1c::orders::{self, Line, Order};
use bystrex_db::sale::exchange_1c;

use crate::error::AdminError;
use crate::Admin;

/// Orders in one `query` answer.
const BATCH: i64 = 500;

pub(super) async fn run(admin: &Admin, mode: &str) -> Result<Reply, AdminError> {
    let db = admin.app.db();
    bystrex_db::sale::ensure(db).await?;
    Ok(match mode {
        "init" => Reply::raw("zip=no\nfile_limit=0"),
        "query" => {
            let found = exchange_1c::query(db, BATCH).await?;
            let list: Vec<Order> = found.into_iter().map(order).collect();
            let now = exchange_1c::now(db).await?;
            Reply::raw(orders::write(&list, &now))
        }
        "success" => {
            exchange_1c::success(db).await?;
            Reply::success("")
        }
        // Changes from 1C are not applied yet; 1C only needs the answer.
        "file" => Reply::success(""),
        _ => Reply::failure(text::UNKNOWN_COMMAND),
    })
}

fn order(found: exchange_1c::ForExport) -> Order {
    let o = found.order;
    let lines = o
        .lines
        .into_iter()
        .zip(found.codes)
        .map(|(l, code)| Line {
            code,
            name: l.name,
            price: l.price,
            quantity: l.quantity,
            sum: l.sum,
        })
        .collect();
    Order {
        id: o.id,
        created_at: o.created_at,
        currency: o.currency,
        price: o.price,
        paid: o.paid,
        canceled: o.canceled,
        status: o.status,
        name: o.name,
        email: o.email,
        phone: o.phone,
        address: o.address,
        comment: o.comment,
        lines,
        delivery: o
            .delivery
            .map(|d| (format!("Delivery {}", d.service), d.price)),
    }
}
