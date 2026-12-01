//! List order as in the database: by `sort`, then newest first, then by descending `id`.

use std::cmp::Reverse;
use std::sync::Arc;

use tantivy::collector::{CustomScorer, CustomSegmentScorer};
use tantivy::columnar::ColumnValues;
use tantivy::{DocId, SegmentReader};

/// Sort key: a larger key is higher in the list. The last item is `id`.
pub(crate) type OrderKey = (Reverse<i64>, i64, i64);

pub(crate) struct Order;

pub(crate) struct OrderSegment {
    sort: Arc<dyn ColumnValues<i64>>,
    date: Arc<dyn ColumnValues<i64>>,
    id: Arc<dyn ColumnValues<i64>>,
}

impl CustomScorer<OrderKey> for Order {
    type Child = OrderSegment;

    fn segment_scorer(&self, reader: &SegmentReader) -> tantivy::Result<OrderSegment> {
        let ff = reader.fast_fields();
        Ok(OrderSegment {
            sort: ff.i64("sort")?.first_or_default_col(500),
            date: ff.i64("date")?.first_or_default_col(0),
            id: ff.i64("id")?.first_or_default_col(0),
        })
    }
}

impl CustomSegmentScorer<OrderKey> for OrderSegment {
    fn score(&mut self, doc: DocId) -> OrderKey {
        (
            Reverse(self.sort.get_val(doc)),
            self.date.get_val(doc),
            self.id.get_val(doc),
        )
    }
}
