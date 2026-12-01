//! List order as in the database: by `sort`, then newest first, then by descending `id`.

use std::cmp::Reverse;
use std::sync::Arc;

use tantivy::collector::sort_key::NaturalComparator;
use tantivy::collector::{SegmentSortKeyComputer, SortKeyComputer};
use tantivy::columnar::ColumnValues;
use tantivy::{DocId, Score, SegmentReader};

/// Sort key: a larger key is higher in the list. The last item is `id`.
pub(crate) type OrderKey = (Reverse<i64>, i64, i64);

pub(crate) struct Order;

pub(crate) struct OrderSegment {
    sort: Arc<dyn ColumnValues<i64>>,
    date: Arc<dyn ColumnValues<i64>>,
    id: Arc<dyn ColumnValues<i64>>,
}

impl SortKeyComputer for Order {
    type SortKey = OrderKey;
    type Child = OrderSegment;
    type Comparator = NaturalComparator;

    fn segment_sort_key_computer(&self, reader: &SegmentReader) -> tantivy::Result<OrderSegment> {
        let ff = reader.fast_fields();
        Ok(OrderSegment {
            sort: ff.i64("sort")?.first_or_default_col(500),
            date: ff.i64("date")?.first_or_default_col(0),
            id: ff.i64("id")?.first_or_default_col(0),
        })
    }
}

impl SegmentSortKeyComputer for OrderSegment {
    type SortKey = OrderKey;
    type SegmentSortKey = OrderKey;
    type SegmentComparator = NaturalComparator;

    fn segment_sort_key(&mut self, doc: DocId, _score: Score) -> OrderKey {
        (
            Reverse(self.sort.get_val(doc)),
            self.date.get_val(doc),
            self.id.get_val(doc),
        )
    }

    fn convert_segment_sort_key(&self, key: OrderKey) -> OrderKey {
        key
    }
}
